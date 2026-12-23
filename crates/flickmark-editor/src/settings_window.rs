use std::num::NonZeroIsize;
use std::rc::Rc;

use flickmark_core::{
    Applied, Hotkey, HotkeyAction, Modifiers, Policy, Settings, SettingsNotice, StartupEntryError,
    closes_window, settings_notice,
};
use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, FocusHandle, Global, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Pixels, Render, Role, ScrollHandle, SharedString,
    Size, StatefulInteractiveElement, Styled, Subscription, Task, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, px, size,
};

use crate::caption::caption_row;
use crate::icons::icon_of;
use crate::menu::MenuFocus;
use crate::text::register_inter;
use crate::theme::{Theme, WindowSurface, window_surface};
use crate::tooltip::hover_time;
use crate::{Error, Log, open_window, win32_handle};

mod controls;
mod dropdown;
mod general;
mod hotkeys;
mod saving;
mod spelling;

use controls::{button, control, group};
use dropdown::Dropdown;

const WORK_AREA_MARGIN: Pixels = px(12.0);
const WIDTH: Pixels = px(460.0);
/// How tall the window opens before its first frame measures its content.
const FIRST_HEIGHT: Pixels = px(620.0);
const SMALLEST: Size<Pixels> = size(px(400.0), px(400.0));
const CONTENT_BOTTOM_PADDING: Pixels = px(16.0);

type Apply = Rc<dyn Fn(Settings) -> Applied>;
/// Reads the settings file's own values as the app holds them now.
type Current = Rc<dyn Fn() -> Settings>;

/// Whether Windows starts this exe at sign-in, read when the window opens, and how
/// to change it.
pub struct StartWithWindows {
    on: bool,
    set: Box<dyn Fn(bool) -> Result<(), StartupEntryError>>,
}

impl StartWithWindows {
    /// `on` as Windows reads it now; `set` changes it to the state the user picked.
    pub fn new(on: bool, set: impl Fn(bool) -> Result<(), StartupEntryError> + 'static) -> Self {
        Self {
            on,
            set: Box::new(set),
        }
    }
}

/// The settings window while it is open, so a second Settings click brings it forward.
struct OpenSettings(WindowHandle<SettingsView>);

impl Global for OpenSettings {}

/// Shows the settings window for the settings `current` reads, or finds the one already
/// open, and gives `opened` its Win32 handle for the app to bring it to the front.
/// Each change is first checked as the settings file would read it, then handed to `apply`,
/// whose outcome the window shows. What `policy` sets is shown, not offered. The
/// start-with-Windows switch shows `startup` and sets the state the user picked; its error is
/// shown and the switch keeps its state. A dialog that fails goes to `log`.
///
/// # Errors
///
/// `opened` gets [`Error::SettingsHidden`] if `policy` keeps the window closed;
/// [`Error::FontLoad`] or [`Error::WindowOpen`] if the window could not open.
pub fn open_settings(
    cx: &mut App,
    current: impl Fn() -> Settings + 'static,
    policy: Policy,
    apply: impl Fn(Settings) -> Applied + 'static,
    startup: StartWithWindows,
    log: impl Fn(&'static str) + 'static,
    opened: impl FnOnce(Result<NonZeroIsize, Error>, &mut App) + 'static,
) {
    if policy.settings_hidden() {
        return opened(Err(Error::SettingsHidden), cx);
    }
    let open = cx.try_global::<OpenSettings>().map(|open| open.0);
    // Err only means the user closed it, and a new one opens.
    if let Some(Ok(win32)) = open.map(|open| open.update(cx, |_, window, _| win32_handle(window))) {
        return opened(Ok(win32), cx);
    }
    if let Err(error) = register_inter(cx) {
        return opened(Err(error), cx);
    }
    let apply: Apply = Rc::new(apply);
    let current: Current = Rc::new(current);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(WIDTH, FIRST_HEIGHT),
            cx,
        ))),
        // Its own caption row, as the editor's; Windows keeps the title for the taskbar.
        titlebar: Some(TitlebarOptions {
            title: Some("Flickmark settings".into()),
            appears_transparent: true,
            ..TitlebarOptions::default()
        }),
        window_min_size: Some(SMALLEST),
        ..WindowOptions::default()
    };
    open_window(
        cx,
        options,
        |window, cx| {
            cx.new(|cx| {
                SettingsView::new(current, policy, apply, startup, Rc::new(log), window, cx)
            })
        },
        |window, cx| {
            opened(
                window.map(|(handle, win32)| {
                    cx.set_global(OpenSettings(handle));
                    win32
                }),
                cx,
            );
        },
    );
}

type Opener = Rc<dyn Fn(&mut App)>;

struct SettingsOpener(Opener);

impl Global for SettingsOpener {}

/// Lets the editor open the settings window with `open`, from its "..." menu and Ctrl+comma. Until
/// this is called, the editor offers no settings.
pub fn follow_settings_opener(cx: &mut App, open: impl Fn(&mut App) + 'static) {
    cx.set_global(SettingsOpener(Rc::new(open)));
}

/// How to open the settings window, once the app has said.
pub(crate) fn settings_opener(cx: &App) -> Option<Opener> {
    cx.try_global::<SettingsOpener>()
        .map(|SettingsOpener(open)| Rc::clone(open))
}

struct SettingsView {
    /// The settings file's own values, read afresh for each render and each change, so a
    /// change made elsewhere (the Options menu) is shown and never written over; what
    /// the policy sets is never written into it.
    current: Current,
    policy: Policy,
    apply: Apply,
    startup: StartWithWindows,
    log: Log,
    /// Glass or solid, as the window opened.
    surface: WindowSurface,
    /// The action whose hotkey the next key press sets.
    recording: Option<HotkeyAction>,
    /// Each dropdown's button, for the keyboard to return to when its menu closes.
    dropdowns: [FocusHandle; Dropdown::ALL.len()],
    /// The dropdown whose menu is open.
    open: Option<(Dropdown, MenuFocus)>,
    notice: Option<SharedString>,
    focus: FocusHandle,
    choosing_folder: Option<Task<()>>,
    content: ScrollHandle,
    /// Whether the window has sized itself to its content, which it does once, after its first
    /// frame is laid out on the monitor it opened on.
    fitted: bool,
    _activation: Subscription,
}

impl SettingsView {
    fn new(
        current: Current,
        policy: Policy,
        apply: Apply,
        startup: StartWithWindows,
        log: Log,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let surface = window_surface(cx);
        window.set_background_appearance(surface.background());
        // A change made from the Options menu while this window was in the background.
        let activation = cx.observe_window_activation(window, |_, _, cx| cx.notify());
        Self {
            current,
            policy,
            apply,
            startup,
            log,
            surface,
            recording: None,
            dropdowns: Dropdown::ALL.map(|_| cx.focus_handle()),
            open: None,
            notice: None,
            focus,
            choosing_folder: None,
            content: ScrollHandle::new(),
            fitted: false,
            _activation: activation,
        }
    }

    /// `changed` if the settings file can hold it and the app applies it; else what stopped it,
    /// with each hotkey another program holds kept at its old key.
    fn change(&mut self, changed: Settings) {
        let changed = match changed.checked() {
            Ok(changed) => changed,
            Err(problems) => return self.tell(&SettingsNotice::Refused(problems)),
        };
        let before = (self.current)();
        let (_kept_by_the_app, notice) = (self.apply)(changed.clone()).outcome(&before, changed);
        self.notice = notice.map(|notice| settings_notice(&notice).into());
    }

    fn tell(&mut self, notice: &SettingsNotice) {
        self.notice = Some(settings_notice(notice).into());
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Settings)) {
        let mut changed = (self.current)();
        edit(&mut changed);
        self.change(changed);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let held = event.keystroke.modifiers;
        let modifiers = Modifiers {
            ctrl: held.control,
            alt: held.alt,
            shift: held.shift,
            win: held.platform,
        };
        let Some(action) = self.recording else {
            if key == "escape" || closes_window(key, modifiers) {
                window.remove_window();
            }
            return;
        };
        // Space or Enter may be the press that started recording, and neither is a hotkey.
        if matches!(key, "space" | "enter") {
            return;
        }
        self.recording = None;
        if !matches!(key, "escape" | "tab") {
            match Hotkey::recorded(key, modifiers) {
                Err(refusal) => self.tell(&SettingsNotice::HotkeyRefused(refusal)),
                Ok(hotkey) => self.set_hotkey(action, hotkey),
            }
        }
        cx.notify();
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance(), self.surface, hover_time(cx));
        let settings = (self.current)();
        let general = group(
            "General",
            theme,
            vec![
                self.dropdown_row(Dropdown::AfterCapture, &settings, theme, cx),
                self.dropdown_row(Dropdown::ToolbarPosition, &settings, theme, cx),
                self.dropdown_row(Dropdown::Thumbnail, &settings, theme, cx),
                self.dropdown_row(Dropdown::CaptureDisplaySize, &settings, theme, cx),
                self.start_with_windows_row(theme, cx),
            ],
        );
        let saving = group("Saving", theme, self.saving_rows(&settings, theme, cx));
        let spelling = group(
            "Spelling",
            theme,
            vec![Self::ignored_words_row(&settings, theme, cx)],
        );
        let hotkeys = group(
            "Hotkeys",
            theme,
            HotkeyAction::ALL
                .map(|action| self.hotkey_row(action, &settings, theme, cx))
                .into(),
        );
        let title = div()
            .text_size(px(13.0))
            .text_color(theme.text)
            .child("Settings");
        if !self.fitted {
            self.fitted = true;
            let content = self.content.clone();
            window.on_next_frame(move |window, cx| fit_to_content(&content, window, cx));
        }
        let content = div()
            .id("settings-content")
            .track_scroll(&self.content)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.0))
            .pb(CONTENT_BOTTOM_PADDING)
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(general)
            .child(saving)
            .child(spelling)
            .child(hotkeys)
            .children(self.notice.clone().map(|notice| {
                div()
                    .id("settings-notice")
                    .role(Role::Status)
                    .aria_label(notice.clone())
                    .px(px(4.0))
                    .text_color(theme.text)
                    .text_size(px(13.0))
                    .child(notice)
            }))
            .child(footer(theme, cx));
        div()
            .id("settings")
            .role(Role::Application)
            .aria_label("Flickmark settings")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.backdrop)
            .child(caption_row(title, div(), window, theme))
            .child(content)
    }
}

const WHY_LINKS_ARE_COPIED: &str = "Flickmark cannot open links. For security it never starts \
    another program, your browser included, and has no network code. Copy a link and paste it \
    into your browser.";

/// The version and the GitHub repository's links, which are copied, never opened: Flickmark
/// starts no other program, a browser included.
fn footer(theme: Theme, cx: &mut Context<SettingsView>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(4.0))
        .px(px(4.0))
        .text_color(theme.text)
        .text_size(px(11.0))
        .child(concat!("Flickmark ", env!("CARGO_PKG_VERSION")))
        .child(link(
            "Source code",
            env!("CARGO_PKG_REPOSITORY"),
            "the GitHub repository",
            theme,
            cx,
        ))
        .child(link(
            "Report an issue",
            concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"),
            "the issues page",
            theme,
            cx,
        ))
        .child(
            control(
                "Why links are copied",
                WHY_LINKS_ARE_COPIED,
                Role::Button,
                false,
                theme,
            )
            .px(px(6.0))
            .child(icon_of("circle-question-mark", theme.text))
            .on_click(cx.listener(|view, _, _, cx| {
                view.notice = Some(WHY_LINKS_ARE_COPIED.into());
                cx.notify();
            })),
        )
}

/// `title` and a button that copies `address`, named with it, telling the user it copied `what`.
fn link(
    title: &'static str,
    address: &'static str,
    what: &'static str,
    theme: Theme,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    div().flex().items_center().gap(px(6.0)).child(title).child(
        button(title, &format!("Copy {address}"), "Copy link", false, theme).on_click(cx.listener(
            move |view, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(address.to_owned()));
                view.notice = Some(format!("Copied the link to {what}.").into());
                cx.notify();
            },
        )),
    )
}

/// Sizes the window to all of `content`, laid out at the scale of the monitor it is on: as tall
/// as its rows, as far as the bottom of its display's work area, past which they scroll.
fn fit_to_content(content: &ScrollHandle, window: &mut Window, cx: &App) {
    let (Some(display), Some(last)) = (
        window.display(cx),
        (0..).map_while(|ix| content.bounds_for_item(ix)).last(),
    ) else {
        return;
    };
    let bounds = window.bounds();
    let overflow = last.bottom() + CONTENT_BOTTOM_PADDING - content.bounds().bottom();
    let room = display.visible_bounds().bottom() - bounds.top();
    let fitted = content_size(bounds.size.height, overflow, room);
    if fitted != bounds.size {
        window.resize(fitted);
    }
}

/// The window size that shows its content whole: `height` changed by `overflow`, how far the
/// content ends below (positive) or above (negative) the bottom of the area it scrolls in, no
/// taller than `room`, the height below the window's top, less a margin.
fn content_size(height: Pixels, overflow: Pixels, room: Pixels) -> Size<Pixels> {
    size(WIDTH, (height + overflow).min(room - WORK_AREA_MARGIN)).max(&SMALLEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_taller_than_its_content_shrinks_to_it() {
        let fitted = content_size(px(992.0), px(-310.0), px(1400.0));
        assert_eq!(fitted, size(WIDTH, px(682.0)));
    }

    #[test]
    fn a_window_shorter_than_its_content_grows_to_it_as_far_as_the_work_area_allows() {
        assert_eq!(
            content_size(px(620.0), px(200.0), px(1400.0)),
            size(WIDTH, px(820.0))
        );
        assert_eq!(
            content_size(px(620.0), px(900.0), px(1000.0)),
            size(WIDTH, px(1000.0) - WORK_AREA_MARGIN)
        );
    }
}
