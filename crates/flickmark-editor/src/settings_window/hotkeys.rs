use flickmark_core::{Hotkey, HotkeyAction, Settings, SettingsNotice};
use gpui::prelude::FluentBuilder;
use gpui::{AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled};

use super::SettingsView;
use super::controls::{button, reset_button, setting_row};
use super::dropdown::DROPDOWN_WIDTH;
use crate::theme::Theme;

impl SettingsView {
    pub(super) fn set_hotkey(&mut self, action: HotkeyAction, hotkey: Hotkey) {
        match (self.current)().hotkeys.used_by_another(action, hotkey) {
            Some(other) => self.tell(&SettingsNotice::HotkeyShared {
                wanted: hotkey,
                other,
            }),
            None => self.edit(|settings| settings.hotkeys.set(action, hotkey)),
        }
    }

    /// The action's hotkey on a button that records the next key pressed, and a reset to its
    /// default while it has another, the only way back to `PrtSc`, which never reaches a window
    /// as a key press.
    pub(super) fn hotkey_row(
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
