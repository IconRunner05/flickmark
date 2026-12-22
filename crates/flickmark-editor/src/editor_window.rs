#[cfg(feature = "field-test")]
pub(crate) mod bench_hooks;
mod card;
mod delivery;
mod input;
mod opening;
mod shadow;
mod spelling;
mod text_input;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use flickmark_core::{
    CaptureDisplaySize, ColorValue, Command, CommandError, CopiedShape, Cropping, Document, Drag,
    History, KeyAction, LineDraft, Looks, PointF, Property, PropertyError, RectF, Restack, Shape,
    ShapeId, TextBlockError, TextEditError, TextOrigin, Tool,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Axis, Context, FocusHandle, Global, InteractiveElement, IntoElement,
    KeyUpEvent, ParentElement, Pixels, Point, Render, RenderImage, Rgba, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, div, px, size,
};

use self::card::{Capture, drop_shadow, glow, image_card};
use self::delivery::Landings;
use self::shadow::Shadow;
use crate::canvas::{OnPointer, Overlay, PaintOver, Previews, document_canvas, render_image};
use crate::caption::{CaptionRow, min_width};
use crate::frost::Frost;
use crate::menu::MenuRow;
use crate::placement::{Fit, MIN_HEIGHT, Placement, capture_display_size, refit_size};
use crate::settings_window::settings_opener;
use crate::shape_menu::ShapeMenu;
use crate::spell_menu::SpellMenu;
use crate::strip::{StripGroup, crop_strip, property_strip};
use crate::text::line_width;
use crate::text_box::{TextBox, paint_outline};
use crate::theme::{CORNER, Theme, WindowSurface};
use crate::tools::{
    Replay, ToolbarMenu, ToolbarMenus, actions, group_rows, more_rows, show_tool, shown_tools,
    toolbar,
};
use crate::tooltip::hover_time;
use crate::{Log, MasksFor};
use text_input::{paint_text_box, take_text_input};

pub use delivery::{Landed, Outputs, ask_save_path};
#[cfg(feature = "field-test")]
pub(crate) use opening::open_with;
pub use opening::{EditorWindow, open};

/// The looks each new editor starts with, and who is told when an editor's strip changes them.
struct RememberedLooks {
    looks: Looks,
    on_changed: OnLooksChanged,
}

type OnLooksChanged = Rc<dyn Fn(&Looks, &mut App)>;

impl Global for RememberedLooks {}

/// Starts each editor opened from now on with `looks`, and calls `on_changed` with an editor's
/// looks each time its property strip changes them, which later editors then start with.
/// Replaces what an earlier call gave.
pub fn remember_looks(cx: &mut App, looks: Looks, on_changed: impl Fn(&Looks, &mut App) + 'static) {
    cx.set_global(RememberedLooks {
        looks,
        on_changed: Rc::new(on_changed),
    });
}

fn remembered_looks(cx: &App) -> Looks {
    cx.try_global::<RememberedLooks>()
        .map(|remembered| remembered.looks.clone())
        .unwrap_or_default()
}

fn looks_changed(looks: &Looks, cx: &mut App) {
    if !cx.has_global::<RememberedLooks>() {
        return;
    }
    let remembered = cx.global_mut::<RememberedLooks>();
    remembered.looks = looks.clone();
    let on_changed = Rc::clone(&remembered.on_changed);
    on_changed(looks, cx);
}

/// What a press held on the zoom controls moves.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Minimap,
    /// A scrollbar's thumb, pressed at `from` in the window with the image at `placement`.
    Bar {
        axis: Axis,
        from: Point<Pixels>,
        placement: Placement,
    },
}

/// A Space-drag in progress: where it started and where the image was then.
#[derive(Clone, Copy)]
struct Pan {
    from: Point<Pixels>,
    placement: Placement,
}

struct EditorView {
    history: History,
    /// What the window opened on; kept until it closes.
    surface: WindowSurface,
    /// The history's document as last drawn, with the Crop tool's draft crop; renewed after
    /// each edit.
    document: Rc<Document>,
    base: Arc<RenderImage>,
    tool: Tool,
    /// Set while the Crop tool is picked, and only then.
    cropping: Option<Cropping>,
    selected: Option<ShapeId>,
    /// The shape Ctrl+C last copied, held in memory only, never on the system clipboard.
    copied: Option<CopiedShape>,
    drag: Option<Drag>,
    text_box: Option<TextBox>,
    /// A line or arrow drawn a click at a time, with where the pointer is over the image.
    line_draft: Option<(LineDraft, PointF)>,
    /// The tool groups' and "..." buttons, and their open menu.
    toolbar_menus: ToolbarMenus,
    /// The right-click menu while it is open.
    menu: Option<ShapeMenu>,
    /// How each tool draws, as the property strip sets it; not part of the document.
    looks: Looks,
    previews: Rc<Previews>,
    /// Held for its lifetime: panels and the canvas reach it through this window.
    _frost: Frost,
    log: Log,
    shift: bool,
    /// `None` while the image is fitted to the canvas, the default and Ctrl+0.
    placement: Option<Placement>,
    /// The scale of the monitor the capture came from, when known.
    capture_scale: Option<f32>,
    /// How large the capture shows at 100%, as last read for a frame.
    display_size: CaptureDisplaySize,
    /// The part of the image the window was last sized round, none until its first frame sizes
    /// it at the scale of the monitor it ended on.
    sized_for: Option<RectF>,
    /// Whether the image card shows through the capture anywhere.
    capture: Capture,
    /// The capture's average colour glowing round the image card.
    glow: Shadow,
    /// The dark shadow the image card casts, over the glow.
    drop_shadow: Shadow,
    /// While a press on the minimap or a scrollbar is held, its drags pan the view.
    held: Option<Held>,
    /// After the picker's "From image", the colour setting the next press on the screenshot
    /// sets.
    sampling: Option<ColorValue>,
    space_held: bool,
    pan: Option<Pan>,
    /// Why the last edit was refused, until the next press.
    notice: Option<SharedString>,
    /// Absent in the bench window, which has nowhere to send the screenshot.
    outputs: Option<Outputs>,
    /// Copies and saves on their way, shown as each lands.
    landings: Landings,
    /// The Save As dialog while it is open.
    save_as: Option<Task<()>>,
    /// Waits for the spell checker's answer about the open box's text.
    spell_check: Option<Task<()>>,
    /// Waits for the spell checker's suggestions for the word the spelling menu opens on.
    suggesting: Option<Task<()>>,
    /// The spelling menu on a word in the open box while it is open.
    spell_menu: Option<SpellMenu>,
    /// How the open box was last drawn, to place its keyboard menu by.
    box_drawn: Rc<Cell<Option<Fit>>>,
    focus: FocusHandle,
    _appearance: Subscription,
    _activation: Subscription,
    _spelling: Subscription,
}

impl EditorView {
    #[expect(
        clippy::too_many_arguments,
        reason = "the document, where it came from and goes, and the window it opens in"
    )]
    fn new(
        document: Document,
        capture_scale: Option<f32>,
        outputs: Option<Outputs>,
        masks: MasksFor,
        log: Log,
        surface: WindowSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let appearance = cx.observe_window_appearance(window, |_, _, cx| cx.notify());
        // Space released in another window never sends this one its key-up.
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.space_held = false;
                view.pan = None;
                cx.notify();
            }
        });
        // Every input path ends in a notify, so this sees each change to the open box.
        let spelling = cx.observe_self(Self::check_spelling);
        let looks = remembered_looks(cx);
        let document = document.with_dim(looks.look(Tool::Spotlight).dim());
        let frost = Frost::new(Arc::clone(document.base()), Rc::clone(&log), window, cx);
        let landings = Landings::new(Rc::clone(&log), cx);
        Self {
            capture: Capture::of(document.base()),
            glow: Shadow::new(glow(document.base().average_color()), Rc::clone(&log)),
            drop_shadow: Shadow::new(drop_shadow(), Rc::clone(&log)),
            base: render_image(document.base()),
            document: Rc::new(document.clone()),
            history: History::new(document),
            tool: Tool::Select,
            cropping: None,
            selected: None,
            copied: None,
            drag: None,
            text_box: None,
            line_draft: None,
            menu: None,
            looks,
            toolbar_menus: ToolbarMenus::new(cx),
            surface,
            previews: Rc::new(Previews::new(masks, Rc::clone(&log))),
            _frost: frost,
            log,
            shift: false,
            capture_scale,
            display_size: capture_display_size(cx),
            sized_for: None,
            placement: None,
            held: None,
            sampling: None,
            space_held: false,
            pan: None,
            notice: None,
            outputs,
            landings,
            save_as: None,
            spell_check: None,
            suggesting: None,
            spell_menu: None,
            box_drawn: Rc::default(),
            focus,
            _appearance: appearance,
            _activation: activation,
            _spelling: spelling,
        }
    }

    fn apply(&mut self, command: Command) {
        // A new crop is shown fitted, whatever the zoom was.
        let refit = matches!(command, Command::SetCrop(_));
        let for_history = match &mut self.cropping {
            Some(cropping) => cropping.take(command, self.history.document()),
            None => Ok(Some(command)),
        };
        let applied = for_history.and_then(|command| match command {
            Some(command) => self.history.apply(command),
            None => Ok(()),
        });
        match applied {
            Ok(()) => {
                if refit {
                    self.placement = None;
                }
                self.refresh();
            }
            Err(error) => self.notice = Some(refusal(&error).into()),
        }
    }

    /// Selects the shape on top, where a copy or paste puts its shape.
    fn select_topmost(&mut self) {
        self.selected = self.document.shapes().last().map(|entry| entry.id);
    }

    /// A strip change: on the open text box, else on the selection, else on how the
    /// current tool draws next.
    fn set_property(&mut self, property: Property) {
        let restyled = if let Some(text_box) = &mut self.text_box {
            text_box.restyle(&mut self.looks, property)
        } else {
            let selected = self.selected.and_then(|id| self.document.shape(id));
            self.looks.set(property, self.tool, selected)
        };
        match restyled {
            Ok(Some(command)) => self.apply(command),
            Ok(None) => {}
            Err(PropertyError::NotPositive(_)) => {
                self.notice = Some("A size must be more than 0, so nothing changed.".into());
            }
        }
    }

    fn more_menu_rows(&self, window: &Window, cx: &App) -> Vec<MenuRow> {
        more_rows(
            &self.history,
            settings_opener(cx).is_some(),
            self.viewport(window).fit_is_actual_size(),
        )
    }

    fn open_text_box(&mut self, origin: TextOrigin) {
        match TextBox::open(origin) {
            Ok(text_box) => self.text_box = Some(text_box),
            Err(error) => self.notice = Some(text_refusal(&error).into()),
        }
    }

    /// The open text box's text and the line being drawn a click at a time each become a shape,
    /// so a toolbar button acts on the document the user sees.
    fn finish_open_edits(&mut self, window: &Window) {
        self.close_text_box(window);
        self.finish_line();
    }

    /// The line being drawn a click at a time becomes a shape in one undo step, if it has
    /// more than its start.
    fn finish_line(&mut self) {
        if let Some((draft, _)) = self.line_draft.take()
            && let Some(command) = draft.finished()
        {
            self.apply(command);
        }
    }

    /// The box's text becomes a shape in one undo step, and the box closes.
    fn close_text_box(&mut self, window: &Window) {
        self.spell_menu = None;
        self.suggesting = None;
        let Some(text_box) = self.text_box.take() else {
            return;
        };
        match text_box.commit(window) {
            Ok(Some(command)) => self.apply(command),
            Ok(None) => {}
            Err(error) => self.notice = Some(text_refusal(&error).into()),
        }
    }

    fn undo_or_redo(&mut self, change: Replay) {
        match change(&mut self.history) {
            Ok(true) => self.refresh(),
            Ok(false) => {}
            Err(error) => self.notice = Some(refusal(&error).into()),
        }
    }

    /// Whether picking `tool` would leave the tool, its group's button and the toolbar menus as
    /// they are. The crop is part of the tool: only the Crop tool holds one.
    fn picking_changes_nothing(&self, tool: Tool, cx: &App) -> bool {
        let shown = shown_tools(cx);
        let mut picked = shown;
        picked.pick(tool);
        tool == self.tool && picked == shown && !self.toolbar_menus.is_open()
    }

    /// Makes `tool` the current tool, shown on its group's button, any open menu closed.
    fn pick_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut App) {
        // Leaving the Crop tool applies its crop.
        if tool != Tool::Crop
            && let Some(cropping) = self.cropping.take()
            && let Some(command) = cropping.applied(self.history.document())
        {
            self.apply(command);
        }
        if tool == Tool::Crop && self.cropping.is_none() {
            self.cropping = Some(Cropping::start(self.tool, self.history.document()));
        }
        self.tool = tool;
        self.refresh();
        show_tool(tool, cx);
        self.toolbar_menus.close(window, cx);
    }

    /// Closes the right-click menu, moving its shape by `picked` if a move was picked.
    fn close_menu(&mut self, picked: Option<Restack>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((menu, to)) = self.menu.take().zip(picked) {
            self.apply(Command::Restack { id: menu.id, to });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Resizes the window round the part of the image the history's crop keeps, on its first
    /// frame and whenever that changes, by the rule it opened with at the scale of the monitor it
    /// is on, keeping its top-left corner on its display. The first frame puts right a window
    /// Windows rescaled on its way to that monitor, or one opened as at 100% with no monitor
    /// known. GPUI cannot move a window, so it does not keep its centre. A maximised or
    /// full-screen window keeps its size.
    fn refit_window(&mut self, window: &mut Window, cx: &App) {
        let kept = self.history.document().kept_area();
        if self.sized_for == Some(kept) {
            return;
        }
        self.sized_for = Some(kept);
        if window.is_maximized() || window.is_fullscreen() {
            return;
        }
        let Some(display) = window.display(cx) else {
            return;
        };
        let smallest = size(min_width(cx), MIN_HEIGHT);
        let origin = window.bounds().origin;
        let work_area = display.visible_bounds();
        let actual_scale = self.actual_scale(window);
        window.resize(refit_size(kept, actual_scale, origin, work_area, smallest));
    }

    fn refresh(&mut self) {
        let history = self.history.document();
        self.document = Rc::new(match self.cropping {
            Some(cropping) => cropping.shown(history),
            None => history.clone(),
        });
        let document = &self.document;
        self.selected = self.selected.filter(|id| document.contains(*id));
        self.menu = self.menu.take().filter(|menu| document.contains(menu.id));
    }
}

fn notice_panel(text: SharedString, theme: Theme) -> impl IntoElement {
    div()
        .id("notice")
        .role(Role::Status)
        .aria_label(text.clone())
        .absolute()
        .bottom(px(16.0))
        .left(px(16.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(CORNER)
        .bg(theme.material)
        .border_1()
        .border_color(theme.hairline)
        .text_color(theme.text)
        .text_size(px(13.0))
        .child(text)
}

fn edit_refusal(error: &TextEditError, pasting: bool) -> &'static str {
    match error {
        TextEditError::TooLong if pasting => {
            "That text is too long to paste. A text box holds up to 10,000 characters."
        }
        TextEditError::TooLong => "A text box holds up to 10,000 characters.",
        TextEditError::NotMeasured(error) => text_refusal(error),
    }
}

fn text_refusal(error: &TextBlockError) -> &'static str {
    match error {
        TextBlockError::SizeNotPositive(_) => "That text has no size, so it cannot be edited.",
        TextBlockError::WidthNotMeasured(_) => {
            "The text could not be measured, so it was not changed."
        }
    }
}

fn refusal(error: &CommandError) -> &'static str {
    match error {
        CommandError::UnknownShape(_) => {
            "That shape is no longer in the image, so nothing changed."
        }
        CommandError::CropOutsideImage(_) => {
            "A crop needs an area inside the image, so the crop was not changed."
        }
    }
}

impl EditorView {
    /// The toolbar: the tools, Undo and Redo, and Copy, Save and Save As, each closing an open
    /// text box first.
    fn caption_controls(
        &self,
        view: &WeakEntity<Self>,
        theme: Theme,
        window: &Window,
        cx: &App,
    ) -> (impl IntoElement + use<>, impl IntoElement + use<>) {
        let picker = view.clone();
        let on_pick = move |tool, window: &mut Window, cx: &mut App| {
            update_while_open(&picker, cx, |view, cx| {
                view.finish_open_edits(window);
                view.pick_tool(tool, window, cx);
                cx.notify();
            });
        };
        let opener = view.clone();
        let on_menu = move |menu: Option<ToolbarMenu>, window: &mut Window, cx: &mut App| {
            update_while_open(&opener, cx, |view, cx| {
                let Some(menu) = menu else {
                    view.toolbar_menus.close(window, cx);
                    cx.notify();
                    return;
                };
                view.finish_open_edits(window);
                let rows = match menu {
                    ToolbarMenu::Tools(group) => group_rows(group, view.tool),
                    ToolbarMenu::More => view.more_menu_rows(window, cx),
                };
                view.toolbar_menus.open(menu, &rows, window, cx);
                cx.notify();
            });
        };
        let actor = view.clone();
        let on_action = move |action: KeyAction, window: &mut Window, cx: &mut App| {
            update_while_open(&actor, cx, |view, cx| {
                view.toolbar_menus.close(window, cx);
                view.finish_open_edits(window);
                view.act(action, window, cx);
                cx.notify();
            });
        };
        let tools = toolbar(
            self.tool,
            shown_tools(cx),
            &self.toolbar_menus,
            theme,
            on_pick,
            on_menu.clone(),
        );
        let actions = actions(
            &self.toolbar_menus,
            &self.more_menu_rows(window, cx),
            theme,
            on_action,
            on_menu,
        );
        (tools, actions)
    }

    /// The property strip for what the next strip change would restyle; or the Crop tool's
    /// Apply and Cancel.
    fn strip(&self, view: &WeakEntity<Self>, theme: Theme) -> Vec<(StripGroup, AnyElement)> {
        if self.cropping.is_some() {
            let actor = view.clone();
            return crop_strip(theme, move |action, window: &mut Window, cx: &mut App| {
                update_while_open(&actor, cx, |view, cx| view.act(action, window, cx));
            });
        }
        let setter = view.clone();
        let on_set = move |property, window: &mut Window, cx: &mut App| {
            update_while_open(&setter, cx, |view, cx| {
                view.set_from_strip(property, window, cx);
            });
        };
        let sampler = view.clone();
        let on_sample = move |value, _: &mut Window, cx: &mut App| {
            update_while_open(&sampler, cx, |view, cx| {
                view.sampling = Some(value);
                cx.notify();
            });
        };
        let (strip_tool, look) = if let Some(text_box) = &self.text_box {
            (text_box.tool(), text_box.look(&self.looks))
        } else {
            let selected = self.selected.and_then(|id| self.document.shape(id));
            self.looks.shown(self.tool, selected)
        };
        property_strip(strip_tool, look, &self.document, theme, on_set, on_sample)
    }

    /// Sets what the strip or the colour picker picked, and remembers a changed look.
    pub(super) fn set_from_strip(
        &mut self,
        property: Property,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.looks.clone();
        self.set_property(property);
        if self.looks != before {
            looks_changed(&self.looks, cx);
        }
        if self.text_box.is_some() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }
}

/// Runs `change` on the editor behind `view` while its window is open.
fn update_while_open(
    view: &WeakEntity<EditorView>,
    cx: &mut App,
    change: impl FnOnce(&mut EditorView, &mut Context<EditorView>),
) {
    // Err only means a late event reached the view as its window closed: nothing is left to change.
    let _ = view.update(cx, change);
}

/// The dashed outline of the text box a text-tool `drag` is dragging out, shown by `preview`,
/// which has no fill to show it by; `None` for any other drag.
fn dragged_out_box(
    drag: Option<&Drag>,
    preview: Option<&Command>,
    accent: Rgba,
) -> Option<PaintOver> {
    let Some(Drag::Draw {
        tool: Tool::Text, ..
    }) = drag
    else {
        return None;
    };
    let Some(Command::Add {
        shape: Shape::Text(block),
        ..
    }) = preview
    else {
        return None;
    };
    let block = block.clone();
    Some(Box::new(move |fit, window, _| {
        paint_outline(&block, fit, accent, window);
    }))
}

impl EditorView {
    /// What the canvas draws over the document this frame.
    fn overlay(&self, input: WeakEntity<Self>, theme: Theme, window: &Window) -> Overlay {
        let preview = match (&self.text_box, &self.line_draft) {
            (Some(text_box), _) => Some(text_box.preview(window)),
            (None, Some((draft, pointer))) => draft.preview(*pointer, self.shift),
            (None, None) => self.drag.as_ref().and_then(|drag| {
                drag.preview(self.shift, |line| line_width(line, window))
                    .expect("a look's text size is a text block's")
            }),
        };
        let shown = preview.as_ref().map_or_else(
            || Rc::clone(&self.document),
            |edit| Rc::new(edit.previewed_on(&self.document)),
        );
        match &self.text_box {
            Some(text_box) => Overlay {
                preview,
                shown,
                moved_by: None,
                selected: None,
                crop_handles: false,
                over: Some(take_text_input(
                    Some(paint_text_box(
                        text_box.clone(),
                        theme,
                        Rc::clone(&self.box_drawn),
                    )),
                    input,
                    self.focus.clone(),
                )),
            },
            None => Overlay {
                over: Some(take_text_input(
                    dragged_out_box(self.drag.as_ref(), preview.as_ref(), theme.accent),
                    input,
                    self.focus.clone(),
                )),
                preview,
                shown,
                moved_by: self
                    .drag
                    .as_ref()
                    .and_then(|drag| drag.translation(self.shift)),
                selected: self.selected,
                crop_handles: self.tool == Tool::Crop,
            },
        }
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.display_size = capture_display_size(cx);
        self.refit_window(window, cx);
        let theme = Theme::for_appearance(window.appearance(), self.surface, hover_time(cx));
        let view = cx.entity().downgrade();
        let restacker = view.clone();
        let speller = view.clone();
        let (toolbar, actions) = self.caption_controls(&view, theme, window, cx);
        let strip = self.strip(&view, theme);
        let input = view.clone();
        let on_pointer: OnPointer = Rc::new(move |pointer, window, cx| {
            update_while_open(&view, cx, |view, cx| view.pointer(pointer, window, cx));
        });
        let overlay = self.overlay(input, theme, window);
        Rc::make_mut(&mut self.previews).update(&self.document, Some(&overlay), window);
        let canvas = document_canvas(
            Rc::clone(&self.document),
            Arc::clone(&self.base),
            self.viewport(window).placement,
            Rc::clone(&self.previews),
            overlay,
            theme,
            on_pointer,
        );
        let zoom = self.zoom_controls(window, theme, cx);
        let backing = self.backing(window);
        let shadows = if theme.has_shadows() {
            vec![self.glow.pieces(window), self.drop_shadow.pieces(window)]
        } else {
            Vec::new()
        };
        div()
            .id("editor")
            .role(Role::Application)
            .aria_label("Flickmark editor")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(self.backdrop(window, theme))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_key_up(cx.listener(|view, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "space" {
                    view.space_held = false;
                }
            }))
            .child(CaptionRow {
                toolbar: toolbar.into_any_element(),
                strip,
                actions: actions.into_any_element(),
                theme,
            })
            .child(image_card(
                div()
                    .size_full()
                    .when(self.sampling.is_some(), Styled::cursor_crosshair)
                    .child(canvas.size_full()),
                zoom,
                shadows,
                backing,
                self.capture,
                theme,
            ))
            .children(
                self.notice
                    .clone()
                    .map(|notice| notice_panel(notice, theme)),
            )
            .children(self.menu.as_ref().map(|menu| {
                menu.element(&self.document, theme, move |picked, window, cx| {
                    update_while_open(&restacker, cx, |view, cx| {
                        view.close_menu(picked, window, cx);
                    });
                })
            }))
            .children(self.spell_menu.as_ref().map(|menu| {
                menu.element(theme, move |picked, window, cx| {
                    update_while_open(&speller, cx, |view, cx| {
                        view.close_spell_menu(picked, window, cx);
                    });
                })
            }))
    }
}

/// An editor on a plain 64 by 48 capture, in a window on GPUI's test platform, sending its
/// Copy and Save to `outputs`.
#[cfg(test)]
fn editor_on(
    cx: &mut gpui::TestAppContext,
    outputs: Option<Outputs>,
) -> (gpui::Entity<EditorView>, &mut gpui::VisualTestContext) {
    let capture = flickmark_core::RgbaImage::new(64, 48, vec![255; 64 * 48 * 4])
        .expect("the capture's bytes match its size");
    cx.add_window_view(|window, cx| {
        EditorView::new(
            Document::new(Arc::new(capture)),
            None,
            outputs,
            Rc::new(|_| None),
            Rc::new(|_| {}),
            WindowSurface::Solid,
            window,
            cx,
        )
    })
}
