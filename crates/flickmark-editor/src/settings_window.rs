use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::rc::Rc;

use flickmark_core::thumbnail_layout::ThumbnailStay;
use flickmark_core::{
    AfterCapture, Applied, Hotkey, HotkeyAction, IgnoredWords, Modifiers, Policy,
    SET_BY_ORGANISATION, SaveFormat, Saving, Settings, SettingsNotice, SettingsProblem,
    StartupEntryError, ToolbarPosition, closes_window, saving_off_reason, settings_notice,
    tooltip_text,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Anchor, AnyElement, App, AppContext, Bounds, ClipboardItem, Context, Div, ElementId,
    FocusHandle, Global, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    PathPromptOptions, Pixels, Render, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Task, TitlebarOptions, Toggled, Window,
    WindowBounds, WindowHandle, WindowOptions, anchored, deferred, div, px, size, svg,
};

use crate::caption::caption_row;
use crate::icons::icon_of;
use crate::menu::{MenuFocus, MenuRow, RowState, expandable};
use crate::spelling::Spelling;
use crate::text::register_inter;
use crate::theme::{CORNER, ControlFill, Theme, WindowSurface, filled, window_surface};
use crate::tooltip::{hover_time, with_tooltip};
use crate::{Error, Log, open_window, win32_handle};

const WORK_AREA_MARGIN: Pixels = px(12.0);
const CLEAR_IGNORED_WORDS: &str = "Clear ignored words";

type Apply = Rc<dyn Fn(Settings) -> Applied>;
/// Reads the settings file's own values as the app holds them now.
type Current = Rc<dyn Fn() -> Settings>;

/// Whether Windows starts this exe at sign-in, read when the window opens, and how
/// to change it.
struct StartWithWindows {
    on: bool,
    set: Box<dyn Fn(bool) -> Result<(), StartupEntryError>>,
}

/// The settings window while it is open, so a second Settings click brings it forward.
struct OpenSettings(WindowHandle<SettingsView>);

impl Global for OpenSettings {}

/// Shows the settings window for the settings `current` reads, or finds the one already
/// open, and returns its Win32 handle for the app to bring it to the front.
/// Each change is first checked as the settings file would read it, then handed to `apply`,
/// whose outcome the window shows. What `policy` sets is shown, not offered. The
/// start-with-Windows switch shows `starts_with_windows` and calls `set_start_with_windows` with
/// the state the user picked; its error is shown and the switch keeps its state. A
/// dialog that fails goes to `log`.
///
/// # Errors
///
/// [`Error::SettingsHidden`] if `policy` keeps the window closed; [`Error::FontLoad`] or
/// [`Error::WindowOpen`] if the window could not open.
pub fn open_settings(
    cx: &mut App,
    current: impl Fn() -> Settings + 'static,
    policy: Policy,
    apply: impl Fn(Settings) -> Applied + 'static,
    starts_with_windows: bool,
    set_start_with_windows: impl Fn(bool) -> Result<(), StartupEntryError> + 'static,
    log: impl Fn(&'static str) + 'static,
) -> Result<NonZeroIsize, Error> {
    if policy.settings_hidden() {
        return Err(Error::SettingsHidden);
    }
    let open = cx.try_global::<OpenSettings>().map(|open| open.0);
    // Err only means the user closed it, and a new one opens.
    if let Some(Ok(win32)) = open.map(|open| open.update(cx, |_, window, _| win32_handle(window))) {
        return Ok(win32);
    }
    register_inter(cx)?;
    let apply: Apply = Rc::new(apply);
    let current: Current = Rc::new(current);
    let startup = StartWithWindows {
        on: starts_with_windows,
        set: Box::new(set_start_with_windows),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(460.0), px(620.0)),
            cx,
        ))),
        // Its own caption row, as the editor's; Windows keeps the title for the taskbar.
        titlebar: Some(TitlebarOptions {
            title: Some("Flickmark settings".into()),
            appears_transparent: true,
            ..TitlebarOptions::default()
        }),
        window_min_size: Some(size(px(400.0), px(400.0))),
        ..WindowOptions::default()
    };
    let (handle, win32) = open_window(cx, options, |window, cx| {
        cx.new(|cx| SettingsView::new(current, policy, apply, startup, Rc::new(log), window, cx))
    })?;
    cx.set_global(OpenSettings(handle));
    Ok(win32)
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
    /// Whether the window has grown to show all of its content, which it does once, after its
    /// first frame is laid out.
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

    fn set_hotkey(&mut self, action: HotkeyAction, hotkey: Hotkey) {
        match (self.current)().hotkeys.used_by_another(action, hotkey) {
            Some(other) => self.tell(&SettingsNotice::HotkeyShared {
                wanted: hotkey,
                other,
            }),
            None => self.edit(|settings| settings.hotkeys.set(action, hotkey)),
        }
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Settings)) {
        let mut changed = (self.current)();
        edit(&mut changed);
        self.change(changed);
    }

    /// Empties the ignored words through the app, and gives open editors the list the app kept.
    fn clear_ignored_words(&mut self, cx: &mut App) {
        self.edit(|settings| settings.ignored_words = IgnoredWords::default());
        if cx.has_global::<Spelling>() {
            cx.global_mut::<Spelling>().ignored = (self.current)().ignored_words;
        }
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

    /// The dialog runs as GPUI's own task after this click, as Save As does.
    fn choose_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let log = Rc::clone(&self.log);
        self.choosing_folder = Some(cx.spawn_in(window, async move |view, cx| {
            let chosen = match dialog.await {
                Ok(Ok(chosen)) => Ok(chosen.and_then(|paths| paths.into_iter().next())),
                Ok(Err(_)) => {
                    log("folder_dialog not_opened");
                    Err(SettingsNotice::NoFolderDialog)
                }
                Err(_) => {
                    log("folder_dialog no_answer");
                    Err(SettingsNotice::NoFolderDialog)
                }
            };
            if view
                .update(cx, |view, cx| view.folder_chosen(chosen, cx))
                .is_err()
            {
                log("folder_dialog window_closed");
            }
        }));
    }

    fn folder_chosen(
        &mut self,
        chosen: Result<Option<PathBuf>, SettingsNotice>,
        cx: &mut Context<Self>,
    ) {
        self.choosing_folder = None;
        match chosen.map(|folder| folder.map(|folder| folder.into_os_string().into_string())) {
            Ok(None) => {}
            Ok(Some(Ok(folder))) => self.edit(|settings| settings.save_folder = Some(folder)),
            Ok(Some(Err(_))) => self.tell(&SettingsNotice::Refused(vec![
                SettingsProblem::InvalidValue {
                    key: "save_folder".into(),
                },
            ])),
            Err(notice) => self.tell(&notice),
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
            window.on_next_frame(move |window, cx| show_all_of(&content, window, cx));
        }
        let content = div()
            .id("settings-content")
            .track_scroll(&self.content)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.0))
            .pb(px(16.0))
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

/// A setting picked from a short list in a dropdown menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dropdown {
    AfterCapture,
    ToolbarPosition,
    Thumbnail,
    Format,
}

/// One choice of a dropdown, as it sets the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    AfterCapture(AfterCapture),
    ToolbarPosition(ToolbarPosition),
    /// `None` turns the thumbnail off.
    Thumbnail(Option<ThumbnailStay>),
    Format(SaveFormat),
}

impl Dropdown {
    const ALL: [Self; 4] = [
        Self::AfterCapture,
        Self::ToolbarPosition,
        Self::Thumbnail,
        Self::Format,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::AfterCapture => "After capture",
            Self::ToolbarPosition => "Toolbar position",
            Self::Thumbnail => "Thumbnail",
            Self::Format => "Format",
        }
    }

    /// The choices offered, in order.
    fn choices(self, settings: &Settings) -> Vec<Choice> {
        match self {
            Self::AfterCapture => [
                AfterCapture::ShowToolbar,
                AfterCapture::Copy,
                AfterCapture::OpenEditor,
            ]
            .map(Choice::AfterCapture)
            .into(),
            Self::ToolbarPosition => [ToolbarPosition::Bottom, ToolbarPosition::Top]
                .map(Choice::ToolbarPosition)
                .into(),
            Self::Thumbnail => std::iter::once(Choice::Thumbnail(None))
                .chain(
                    ThumbnailStay::offered(settings.thumbnail_stay)
                        .into_iter()
                        .map(|stay| Choice::Thumbnail(Some(stay))),
                )
                .collect(),
            Self::Format => [SaveFormat::Png, SaveFormat::Jpg, SaveFormat::Bmp]
                .map(Choice::Format)
                .into(),
        }
    }

    /// The choice `settings` holds.
    fn current(self, settings: &Settings) -> Choice {
        match self {
            Self::AfterCapture => Choice::AfterCapture(settings.after_capture),
            Self::ToolbarPosition => Choice::ToolbarPosition(settings.toolbar_position),
            Self::Thumbnail => {
                Choice::Thumbnail(settings.show_thumbnail.then_some(settings.thumbnail_stay))
            }
            Self::Format => Choice::Format(settings.save_format),
        }
    }
}

impl Choice {
    fn name(self) -> String {
        match self {
            Self::AfterCapture(AfterCapture::ShowToolbar) => "Show the toolbar".to_owned(),
            Self::AfterCapture(AfterCapture::Copy) => "Copy".to_owned(),
            Self::AfterCapture(AfterCapture::OpenEditor) => "Open in editor".to_owned(),
            Self::ToolbarPosition(ToolbarPosition::Bottom) => "Bottom".to_owned(),
            Self::ToolbarPosition(ToolbarPosition::Top) => "Top".to_owned(),
            Self::Thumbnail(None) => "Off".to_owned(),
            Self::Thumbnail(Some(stay)) => stay.name(),
            Self::Format(format) => format.name().to_owned(),
        }
    }

    fn set(self, settings: &mut Settings) {
        match self {
            Self::AfterCapture(after) => settings.after_capture = after,
            Self::ToolbarPosition(position) => settings.toolbar_position = position,
            Self::Thumbnail(None) => settings.show_thumbnail = false,
            Self::Thumbnail(Some(stay)) => {
                settings.show_thumbnail = true;
                settings.thumbnail_stay = stay;
            }
            Self::Format(format) => settings.save_format = format,
        }
    }
}

impl SettingsView {
    /// `dropdown` named for its setting, showing the current choice on a button that opens the
    /// choices' menu by click, Enter, Space or Alt+Down.
    fn dropdown_row(
        &self,
        dropdown: Dropdown,
        settings: &Settings,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        setting_row(dropdown.name(), theme)
            .child(self.dropdown(dropdown, settings, theme, cx))
            .into_any_element()
    }

    fn dropdown(
        &self,
        dropdown: Dropdown,
        settings: &Settings,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let choices = dropdown.choices(settings);
        let current = dropdown.current(settings);
        let focus = self
            .open
            .as_ref()
            .filter(|(open, _)| *open == dropdown)
            .map(|(_, focus)| focus);
        let open = focus.is_some();
        let shown = current.name();
        let name = format!("{}: {shown}", dropdown.name());
        let view = cx.entity().downgrade();
        let set_open = move |open: bool, window: &mut Window, cx: &mut App| {
            view.update(cx, |view, cx| view.set_open(dropdown, open, window, cx))
                .expect("a settings control lives only while its window's view does");
        };
        let on_click = set_open.clone();
        let on_key = set_open.clone();
        let button = control(&name, &name, Role::Button, open, theme)
            .track_focus(&self.dropdowns[dropdown as usize])
            .w(DROPDOWN_WIDTH)
            .border_1()
            .border_color(theme.hairline)
            .justify_between()
            .child(div().truncate().child(shown))
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(10.0))
                    .text_color(theme.text),
            );
        let button = expandable(button, open, set_open)
            .on_click(move |_, window, cx| on_click(!open, window, cx))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "down" && event.keystroke.modifiers.alt {
                    on_key(true, window, cx);
                    cx.stop_propagation();
                }
            });
        let menu = focus.map(|focus| {
            let rows = menu_rows(&choices, current);
            let view = cx.entity().downgrade();
            let menu = focus.element(
                "dropdown-menu",
                dropdown.name(),
                &rows,
                theme,
                move |picked: Option<usize>, window: &mut Window, cx: &mut App| {
                    view.update(cx, |view, cx| {
                        if let Some(choice) = picked.map(|index| choices[index]) {
                            view.edit(|settings| choice.set(settings));
                        }
                        view.set_open(dropdown, false, window, cx);
                    })
                    .expect("a settings menu lives only while its window's view does");
                },
            );
            div().absolute().top(px(32.0)).right_0().child(deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .snap_to_window()
                    .child(menu),
            ))
        });
        div().relative().child(button).children(menu)
    }

    /// Opens `dropdown`'s menu, the keyboard on its checked choice, or closes it, the keyboard
    /// back on its button.
    fn set_open(
        &mut self,
        dropdown: Dropdown,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if open {
            let settings = (self.current)();
            let rows = menu_rows(&dropdown.choices(&settings), dropdown.current(&settings));
            self.open = Some((dropdown, MenuFocus::open(&rows, window, cx)));
        } else if self.open.take().is_some() {
            window.focus(&self.dropdowns[dropdown as usize], cx);
        }
        cx.notify();
    }

    fn start_with_windows_row(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let on = self.startup.on;
        setting_row("Start with Windows", theme)
            .child(
                switch("Start with Windows", on, theme).on_click(cx.listener(
                    move |view, _, _, cx| {
                        let wanted = !view.startup.on;
                        match (view.startup.set)(wanted) {
                            Ok(()) => {
                                view.startup.on = wanted;
                                view.notice = None;
                            }
                            Err(error) => {
                                view.tell(&SettingsNotice::StartWithWindowsUnchanged {
                                    wanted,
                                    error,
                                });
                            }
                        }
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }

    /// The save folder and format, with what the organisation's policy sets shown as set and
    /// not offered for change, and neither shown when the policy turns saving off.
    fn saving_rows(
        &self,
        settings: &Settings,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (policy_folder, png_only) = match self.policy.saving() {
            Saving::Off(off) => {
                return vec![
                    setting_row("Saving", theme)
                        .child(set_by_policy(saving_off_reason(*off), theme))
                        .into_any_element(),
                ];
            }
            Saving::Allowed { folder, png_only } => (folder.clone(), *png_only),
        };
        let folder = match policy_folder {
            Some(folder) => setting_row("Folder", theme)
                .child(shown_value(folder, theme))
                .child(set_by_policy(SET_BY_ORGANISATION, theme)),
            None => setting_row("Folder", theme)
                .child(shown_value(
                    settings
                        .save_folder
                        .clone()
                        .unwrap_or_else(|| "Pictures\\Screenshots".to_owned()),
                    theme,
                ))
                .when(settings.save_folder.is_some(), |row| {
                    row.child(
                        reset_button("Use the default folder", theme).on_click(cx.listener(
                            |view, _, _, cx| {
                                view.edit(|settings| settings.save_folder = None);
                                cx.notify();
                            },
                        )),
                    )
                })
                .child(
                    button("Choose folder", "Choose folder", "Change...", false, theme).on_click(
                        cx.listener(|view, _, window, cx| view.choose_folder(window, cx)),
                    ),
                ),
        };
        let format = if png_only {
            setting_row("Format", theme)
                .child(shown_value(SaveFormat::Png.name().to_owned(), theme))
                .child(set_by_policy(SET_BY_ORGANISATION, theme))
                .into_any_element()
        } else {
            self.dropdown_row(Dropdown::Format, settings, theme, cx)
        };
        vec![folder.into_any_element(), format]
    }

    /// How many words the user chose to ignore when spell checking, and a button that clears
    /// them, dimmed and out of reach while there are none.
    fn ignored_words_row(settings: &Settings, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let count = settings.ignored_words.len();
        let clear = button(
            CLEAR_IGNORED_WORDS,
            CLEAR_IGNORED_WORDS,
            "Clear",
            false,
            theme,
        );
        let clear = if count == 0 {
            clear.tab_stop(false).text_color(theme.dimmed)
        } else {
            clear.on_click(cx.listener(|view, _, _, cx| {
                view.clear_ignored_words(cx);
                cx.notify();
            }))
        };
        setting_row("Ignored words", theme)
            .child(shown_value(word_count(count), theme))
            .child(clear)
            .into_any_element()
    }

    /// The action's hotkey on a button that records the next key pressed, and a reset to its
    /// default while it has another, the only way back to `PrtSc`, which never reaches a window
    /// as a key press.
    fn hotkey_row(
        &self,
        action: HotkeyAction,
        settings: &Settings,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let recording = self.recording == Some(action);
        let hotkey = settings.hotkeys.get(action);
        let default = Settings::default().hotkeys.get(action);
        let shown = if recording {
            "Press a hotkey...".to_owned()
        } else {
            hotkey.to_string()
        };
        let name = format!("{} hotkey: {shown}", action.name());
        setting_row(action.name(), theme)
            .when(hotkey != default, |row| {
                row.child(
                    reset_button(&format!("Reset {} hotkey", action.name()), theme).on_click(
                        cx.listener(move |view, _, _, cx| {
                            view.set_hotkey(action, default);
                            cx.notify();
                        }),
                    ),
                )
            })
            .child(
                button(
                    &format!("{} hotkey", action.name()),
                    &name,
                    &shown,
                    recording,
                    theme,
                )
                .w(DROPDOWN_WIDTH)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.recording = Some(action);
                    window.focus(&view.focus, cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }
}

/// How wide a dropdown or hotkey button is, so the controls line up down the window.
const DROPDOWN_WIDTH: Pixels = px(180.0);

/// The number of ignored words as shown beside the button that clears them.
fn word_count(count: usize) -> String {
    match count {
        0 => "None".to_owned(),
        1 => "1 word".to_owned(),
        _ => format!("{count} words"),
    }
}

/// The menu rows of `choices`, `current` checked.
fn menu_rows(choices: &[Choice], current: Choice) -> Vec<MenuRow> {
    choices
        .iter()
        .map(|&choice| MenuRow {
            icon: None,
            name: choice.name().into(),
            keys: "",
            state: RowState::Choice {
                checked: choice == current,
            },
        })
        .collect()
}

const WHY_LINKS_ARE_COPIED: &str = "Flickmark cannot open links. For security it never starts \
    another program, your browser included, and has no network code. Copy a link and paste it \
    into your browser.";

/// The version and the GitHub repository's links, which are copied, never opened: Flickmark
/// starts no other program, a browser included.
fn footer(theme: Theme, cx: &mut Context<SettingsView>) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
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
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(div().child("\u{b7}"))
        .child(title)
        .child(
            button(title, &format!("Copy {address}"), "Copy link", false, theme).on_click(
                cx.listener(move |view, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(address.to_owned()));
                    view.notice = Some(format!("Copied the link to {what}.").into());
                    cx.notify();
                }),
            ),
        )
}

/// Grows the window by as much of `content` as is scrolled out of view, as far as the bottom
/// of its display's work area; past that the content scrolls.
fn show_all_of(content: &ScrollHandle, window: &mut Window, cx: &App) {
    let hidden = content.max_offset().y;
    let bounds = window.bounds();
    let room = window.display(cx).map_or(px(0.0), |display| {
        display.visible_bounds().bottom() - bounds.bottom()
    });
    let grow = hidden.min(room - WORK_AREA_MARGIN);
    if grow > px(0.0) {
        window.resize(size(bounds.size.width, bounds.size.height + grow));
    }
}

/// `title` over one rounded panel holding `rows`, a hairline between each.
fn group(title: &'static str, theme: Theme, rows: Vec<AnyElement>) -> impl IntoElement {
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index > 0, |row| {
                row.border_t_1().border_color(theme.hairline)
            })
            .child(row)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .px(px(4.0))
                .text_color(theme.text)
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .id(title)
                .role(Role::Group)
                .aria_label(title)
                .flex()
                .flex_col()
                .rounded(px(10.0))
                .bg(theme.material)
                .border_1()
                .border_color(theme.hairline)
                .children(rows),
        )
}

/// A row of a group: `label` on the left, the controls added to it on the right.
fn setting_row(label: &'static str, theme: Theme) -> Div {
    div()
        .min_h(px(40.0))
        .px(px(12.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .text_color(theme.text)
                .text_size(px(13.0))
                .child(label),
        )
}

fn shown_value(text: String, theme: Theme) -> Div {
    div()
        .max_w(px(200.0))
        .truncate()
        .text_color(theme.text)
        .text_size(px(13.0))
        .child(text)
}

/// A sentence saying the policy decides this, read out by a screen reader.
fn set_by_policy(text: &'static str, theme: Theme) -> Stateful<Div> {
    div()
        .id(text)
        .role(Role::Label)
        .aria_label(text)
        .text_color(theme.text)
        .text_size(px(12.0))
        .child(text)
}

/// An on/off switch named `name`, which UI Automation reads as a check box, on while `on`.
fn switch(name: &'static str, on: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(name)
        .focusable()
        .tab_stop(true)
        .role(Role::CheckBox)
        .aria_label(name)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .map(|element| with_tooltip(element, tooltip_text(name, None), theme))
        .map(|switch| filled(switch, ControlFill::Neutral, theme))
        .w(px(36.0))
        .h(px(20.0))
        .p(px(1.0))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(theme.hairline)
        .when(on, |switch| switch.bg(theme.accent).justify_end())
        .when(!on, |switch| switch.bg(theme.hover).justify_start())
        .child(div().size(px(16.0)).rounded_full().bg(if on {
            theme.on_accent
        } else {
            theme.text
        }))
}

/// A small button named `name` showing the reset icon.
fn reset_button(name: &str, theme: Theme) -> Stateful<Div> {
    control(name, name, Role::Button, false, theme)
        .px(px(6.0))
        .child(icon_of("rotate-ccw", theme.text))
}

/// A focusable control named `name` for UI Automation, reachable by Tab, activated by click,
/// Enter or Space, accented while `pressed`.
fn control(id: &str, name: &str, role: Role, pressed: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.to_owned().into()))
        .focusable()
        .tab_stop(true)
        .role(role)
        .aria_label(SharedString::from(name.to_owned()))
        .map(|element| with_tooltip(element, tooltip_text(name, None), theme))
        .map(|control| filled(control, ControlFill::Neutral, theme))
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(CORNER)
        .text_color(theme.text)
        .text_size(px(13.0))
        .when(pressed, |control| control.bg(theme.hover))
        .when(!pressed, |control| {
            control.hover(move |control| control.bg(theme.hover))
        })
}

fn button(id: &str, name: &str, text: &str, pressed: bool, theme: Theme) -> Stateful<Div> {
    control(id, name, Role::Button, pressed, theme)
        .border_1()
        .border_color(theme.hairline)
        .justify_center()
        .child(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ignored_words_are_counted_in_words_and_none_when_there_are_none() {
        assert_eq!(word_count(0), "None");
        assert_eq!(word_count(1), "1 word");
        assert_eq!(word_count(128), "128 words");
    }
}
