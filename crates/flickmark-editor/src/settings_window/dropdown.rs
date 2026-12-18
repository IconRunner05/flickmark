use flickmark_core::thumbnail_layout::ThumbnailStay;
use flickmark_core::{AfterCapture, CaptureDisplaySize, SaveFormat, Settings, ToolbarPosition};
use gpui::{
    Anchor, AnyElement, App, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Pixels, Role, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, px, svg,
};

use super::SettingsView;
use super::controls::{control, setting_row};
use crate::menu::{MenuFocus, MenuRow, RowState, expandable};
use crate::theme::Theme;

/// A setting picked from a short list in a dropdown menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dropdown {
    AfterCapture,
    ToolbarPosition,
    Thumbnail,
    CaptureDisplaySize,
    Format,
}

/// One choice of a dropdown, as it sets the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    AfterCapture(AfterCapture),
    ToolbarPosition(ToolbarPosition),
    /// `None` turns the thumbnail off.
    Thumbnail(Option<ThumbnailStay>),
    CaptureDisplaySize(CaptureDisplaySize),
    Format(SaveFormat),
}

impl Dropdown {
    pub(super) const ALL: [Self; 5] = [
        Self::AfterCapture,
        Self::ToolbarPosition,
        Self::Thumbnail,
        Self::CaptureDisplaySize,
        Self::Format,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::AfterCapture => "After capture",
            Self::ToolbarPosition => "Toolbar position",
            Self::Thumbnail => "Thumbnail",
            Self::CaptureDisplaySize => "Show captures at",
            Self::Format => "Format",
        }
    }

    /// The choices offered, in order.
    pub(super) fn choices(self, settings: &Settings) -> Vec<Choice> {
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
            Self::CaptureDisplaySize => [
                CaptureDisplaySize::OnScreen,
                CaptureDisplaySize::ActualPixels,
            ]
            .map(Choice::CaptureDisplaySize)
            .into(),
            Self::Format => [SaveFormat::Png, SaveFormat::Jpg, SaveFormat::Bmp]
                .map(Choice::Format)
                .into(),
        }
    }

    /// The choice `settings` holds.
    pub(super) fn current(self, settings: &Settings) -> Choice {
        match self {
            Self::AfterCapture => Choice::AfterCapture(settings.after_capture),
            Self::ToolbarPosition => Choice::ToolbarPosition(settings.toolbar_position),
            Self::Thumbnail => {
                Choice::Thumbnail(settings.show_thumbnail.then_some(settings.thumbnail_stay))
            }
            Self::CaptureDisplaySize => Choice::CaptureDisplaySize(settings.capture_display_size),
            Self::Format => Choice::Format(settings.save_format),
        }
    }
}

impl Choice {
    pub(super) fn name(self) -> String {
        match self {
            Self::AfterCapture(AfterCapture::ShowToolbar) => "Show the toolbar".to_owned(),
            Self::AfterCapture(AfterCapture::Copy) => "Copy".to_owned(),
            Self::AfterCapture(AfterCapture::OpenEditor) => "Open in editor".to_owned(),
            Self::ToolbarPosition(ToolbarPosition::Bottom) => "Bottom".to_owned(),
            Self::ToolbarPosition(ToolbarPosition::Top) => "Top".to_owned(),
            Self::Thumbnail(None) => "Off".to_owned(),
            Self::Thumbnail(Some(stay)) => stay.name(),
            Self::CaptureDisplaySize(CaptureDisplaySize::OnScreen) => {
                "Their size on screen".to_owned()
            }
            Self::CaptureDisplaySize(CaptureDisplaySize::ActualPixels) => {
                "Actual pixels".to_owned()
            }
            Self::Format(format) => format.name().to_owned(),
        }
    }

    pub(super) fn set(self, settings: &mut Settings) {
        match self {
            Self::AfterCapture(after) => settings.after_capture = after,
            Self::ToolbarPosition(position) => settings.toolbar_position = position,
            Self::Thumbnail(None) => settings.show_thumbnail = false,
            Self::Thumbnail(Some(stay)) => {
                settings.show_thumbnail = true;
                settings.thumbnail_stay = stay;
            }
            Self::CaptureDisplaySize(size) => settings.capture_display_size = size,
            Self::Format(format) => settings.save_format = format,
        }
    }
}

impl SettingsView {
    /// `dropdown` named for its setting, showing the current choice on a button that opens the
    /// choices' menu by click, Enter, Space or Alt+Down.
    pub(super) fn dropdown_row(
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

    pub(super) fn dropdown(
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
                            // Open editors show the new size on their next frame.
                            if let Choice::CaptureDisplaySize(_) = choice {
                                cx.refresh_windows();
                            }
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
    pub(super) fn set_open(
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
}

/// How wide a dropdown or hotkey button is, so the controls line up down the window.
pub(super) const DROPDOWN_WIDTH: Pixels = px(180.0);

/// The menu rows of `choices`, `current` checked.
pub(super) fn menu_rows(choices: &[Choice], current: Choice) -> Vec<MenuRow> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_captures_at_offers_their_size_on_screen_and_actual_pixels_and_sets_each() {
        let mut settings = Settings::default();
        let dropdown = Dropdown::CaptureDisplaySize;
        assert_eq!(dropdown.current(&settings).name(), "Their size on screen");
        let choices = dropdown.choices(&settings);
        let names: Vec<String> = choices.iter().map(|choice| choice.name()).collect();
        assert_eq!(names, ["Their size on screen", "Actual pixels"]);
        for choice in choices.into_iter().rev() {
            choice.set(&mut settings);
            assert_eq!(dropdown.current(&settings), choice);
        }
        assert_eq!(settings.capture_display_size, CaptureDisplaySize::OnScreen);
    }
}
