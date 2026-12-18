use std::path::PathBuf;
use std::rc::Rc;

use flickmark_core::{
    SET_BY_ORGANISATION, SaveFormat, Saving, Settings, SettingsNotice, SettingsProblem,
    saving_off_reason,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, PathPromptOptions, StatefulInteractiveElement,
    Window,
};

use super::SettingsView;
use super::controls::{button, reset_button, set_by_policy, setting_row, shown_value};
use super::dropdown::Dropdown;
use crate::theme::Theme;

impl SettingsView {
    /// The save folder and format, with what the organisation's policy sets shown as set and
    /// not offered for change, and neither shown when the policy turns saving off.
    pub(super) fn saving_rows(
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

    /// The dialog runs as GPUI's own task after this click, as Save As does.
    pub(super) fn choose_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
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

    pub(super) fn folder_chosen(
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
