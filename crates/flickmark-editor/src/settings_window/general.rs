use flickmark_core::SettingsNotice;
use gpui::{AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement};

use super::SettingsView;
use super::controls::{setting_row, switch};
use crate::theme::Theme;

impl SettingsView {
    pub(super) fn start_with_windows_row(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
}
