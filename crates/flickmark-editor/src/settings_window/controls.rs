use flickmark_core::tooltip_text;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Toggled, div, px,
};

use crate::icons::icon_of;
use crate::theme::{CORNER, ControlFill, Theme, filled};
use crate::tooltip::with_tooltip;

/// `title` over one rounded panel holding `rows`, a hairline between each.
pub(super) fn group(title: &'static str, theme: Theme, rows: Vec<AnyElement>) -> impl IntoElement {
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
pub(super) fn setting_row(label: &'static str, theme: Theme) -> Div {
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

pub(super) fn shown_value(text: String, theme: Theme) -> Div {
    div()
        .max_w(px(200.0))
        .truncate()
        .text_color(theme.text)
        .text_size(px(13.0))
        .child(text)
}

/// A sentence saying the policy decides this, read out by a screen reader.
pub(super) fn set_by_policy(text: &'static str, theme: Theme) -> Stateful<Div> {
    div()
        .id(text)
        .role(Role::Label)
        .aria_label(text)
        .text_color(theme.text)
        .text_size(px(12.0))
        .child(text)
}

/// An on/off switch named `name`, which UI Automation reads as a check box, on while `on`.
pub(super) fn switch(name: &'static str, on: bool, theme: Theme) -> Stateful<Div> {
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
pub(super) fn reset_button(name: &str, theme: Theme) -> Stateful<Div> {
    control(name, name, Role::Button, false, theme)
        .px(px(6.0))
        .child(icon_of("rotate-ccw", theme.text))
}

/// A focusable control named `name` for UI Automation, reachable by Tab, activated by click,
/// Enter or Space, accented while `pressed`.
pub(super) fn control(
    id: &str,
    name: &str,
    role: Role,
    pressed: bool,
    theme: Theme,
) -> Stateful<Div> {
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

pub(super) fn button(
    id: &str,
    name: &str,
    text: &str,
    pressed: bool,
    theme: Theme,
) -> Stateful<Div> {
    control(id, name, Role::Button, pressed, theme)
        .border_1()
        .border_color(theme.hairline)
        .justify_center()
        .child(text.to_owned())
}
