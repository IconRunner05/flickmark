use flickmark_core::{TabDirection, ToolbarControl};
use windows::Win32::Foundation::HWND;

use crate::{Error, key_taken};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
    VIRTUAL_KEY, VK_C, VK_DOWN, VK_E, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_S, VK_SPACE,
    VK_TAB, VK_UP, VK_W,
};

const SHIFT_NUDGE: i32 = 10;

/// A key the overlay holds as a hotkey while it is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Key {
    /// Chooses this toolbar control, wherever the focus is.
    Choose(ToolbarControl),
    /// Chooses the focused toolbar control.
    Press,
    /// Moves the toolbar's focus one control along.
    Focus(TabDirection),
    Nudge(i32, i32),
    SaveAs,
    /// Switches between drawing a region and picking a window.
    SwitchMode,
}

pub(super) const KEYS: [(HOT_KEY_MODIFIERS, VIRTUAL_KEY, Key); 20] = [
    (MOD_NOREPEAT, VK_ESCAPE, Key::Choose(ToolbarControl::Cancel)),
    (MOD_NOREPEAT, VK_RETURN, Key::Press),
    (MOD_NOREPEAT, VK_SPACE, Key::Press),
    (
        HOT_KEY_MODIFIERS(MOD_NOREPEAT.0 | MOD_CONTROL.0),
        VK_S,
        Key::Choose(ToolbarControl::Save),
    ),
    (
        HOT_KEY_MODIFIERS(MOD_NOREPEAT.0 | MOD_CONTROL.0 | MOD_SHIFT.0),
        VK_S,
        Key::SaveAs,
    ),
    (MOD_NOREPEAT, VK_C, Key::Choose(ToolbarControl::Copy)),
    (MOD_NOREPEAT, VK_S, Key::Choose(ToolbarControl::Save)),
    (
        HOT_KEY_MODIFIERS(MOD_NOREPEAT.0 | MOD_SHIFT.0),
        VK_S,
        Key::SaveAs,
    ),
    (MOD_NOREPEAT, VK_E, Key::Choose(ToolbarControl::Edit)),
    (MOD_NOREPEAT, VK_W, Key::SwitchMode),
    (
        HOT_KEY_MODIFIERS(0),
        VK_TAB,
        Key::Focus(TabDirection::Forward),
    ),
    (MOD_SHIFT, VK_TAB, Key::Focus(TabDirection::Back)),
    (HOT_KEY_MODIFIERS(0), VK_LEFT, Key::Nudge(-1, 0)),
    (HOT_KEY_MODIFIERS(0), VK_RIGHT, Key::Nudge(1, 0)),
    (HOT_KEY_MODIFIERS(0), VK_UP, Key::Nudge(0, -1)),
    (HOT_KEY_MODIFIERS(0), VK_DOWN, Key::Nudge(0, 1)),
    (MOD_SHIFT, VK_LEFT, Key::Nudge(-SHIFT_NUDGE, 0)),
    (MOD_SHIFT, VK_RIGHT, Key::Nudge(SHIFT_NUDGE, 0)),
    (MOD_SHIFT, VK_UP, Key::Nudge(0, -SHIFT_NUDGE)),
    (MOD_SHIFT, VK_DOWN, Key::Nudge(0, SHIFT_NUDGE)),
];

/// Holds each overlay key as a hotkey of `first`, skipping one another program holds, and
/// returns the shortcuts of every action left with no key at all, each as its keys joined by
/// " or ", for the user to be told. An action that keeps one of its keys still works.
///
/// # Errors
///
/// [`Error::KeyRefused`] if Windows refuses a key for any other reason.
pub(super) fn take_keys(first: HWND) -> Result<Vec<String>, Error> {
    let held: Vec<bool> = (0..)
        .zip(KEYS)
        .map(|(id, (modifiers, key, _))| {
            // SAFETY: `first` is an overlay window of this thread; a refusal is returned.
            key_taken(unsafe { RegisterHotKey(Some(first), id, modifiers, u32::from(key.0)) })
        })
        .collect::<Result<_, _>>()?;
    let mut lost = Vec::new();
    for (index, (_, _, action)) in KEYS.iter().enumerate() {
        let same: Vec<usize> = (0..KEYS.len())
            .filter(|&other| KEYS[other].2 == *action)
            .collect();
        if same[0] == index && same.iter().all(|&other| !held[other]) {
            let names: Vec<String> = same
                .iter()
                .map(|&other| name(KEYS[other].0, KEYS[other].1))
                .collect();
            lost.push(names.join(" or "));
        }
    }
    Ok(lost)
}

/// The key as a person names it, such as `Ctrl+Shift+S`.
fn name(modifiers: HOT_KEY_MODIFIERS, key: VIRTUAL_KEY) -> String {
    let mut name = String::new();
    if modifiers.0 & MOD_CONTROL.0 != 0 {
        name += "Ctrl+";
    }
    if modifiers.0 & MOD_SHIFT.0 != 0 {
        name += "Shift+";
    }
    name + match key {
        VK_ESCAPE => "Esc",
        VK_RETURN => "Enter",
        VK_SPACE => "Space",
        VK_TAB => "Tab",
        VK_LEFT => "Left",
        VK_RIGHT => "Right",
        VK_UP => "Up",
        VK_DOWN => "Down",
        VK_C => "C",
        VK_E => "E",
        VK_S => "S",
        VK_W => "W",
        _ => unreachable!("every key in KEYS has a name here"),
    }
}

pub(super) fn free_keys(first: HWND) {
    for (id, _) in (0..).zip(KEYS) {
        // SAFETY: unregistering an id this window may not hold only returns an error.
        let _ = unsafe { UnregisterHotKey(Some(first), id) };
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::ERROR_INVALID_WINDOW_HANDLE;

    use super::*;

    #[test]
    fn every_overlay_key_has_its_own_name() {
        let mut names: Vec<String> = KEYS
            .iter()
            .map(|&(modifiers, key, _)| name(modifiers, key))
            .collect();
        names.sort();
        names.dedup();
        assert_eq!(
            names.len(),
            KEYS.len(),
            "two overlay keys share a name: {names:?}"
        );
    }

    #[test]
    fn a_key_windows_refuses_for_another_reason_is_an_error_not_a_held_key() {
        // No window has this handle, so Windows refuses every key for that, not because
        // another program holds it.
        let refused = take_keys(HWND(std::ptr::without_provenance_mut(0x7FFF_FFF0)));
        let Err(Error::KeyRefused(error)) = refused else {
            panic!("a key refused for no window was taken as held: {refused:?}");
        };
        assert_eq!(error.code(), ERROR_INVALID_WINDOW_HANDLE.to_hresult());
    }
}
