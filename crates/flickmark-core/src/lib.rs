//! The document a capture is marked up in: shapes, commands with undo, text and settings
//! types. Pure Rust, with no OS calls or I/O.

#![forbid(unsafe_code)]

pub mod chrome;
pub mod thumbnail_layout;

mod bubble;
mod capture_mode;
mod capture_panel;
mod delivery;
mod document;
mod drag;
mod drawing;
mod history;
mod image;
mod keys;
mod line_draft;
mod look;
mod looks;
mod options_menu;
mod policy;
mod screen;
mod selection;
mod settings;
mod settings_change;
mod spelling;
mod startup;
mod step;
mod strip;
mod text;
mod text_edit;
mod timer;
mod tool;
mod toolbar;
mod window_pick;

pub use bubble::Bubble;
pub use capture_mode::CaptureMode;
pub use capture_panel::{CapturePanel, PanelOutcome};
pub use delivery::{
    Delivered, DeliveryError, Output, SET_BY_ORGANISATION, delivery_notice, save_as_notice,
    saving_off_notice, saving_off_reason,
};
pub use document::{
    Border, BorderWidth, Color, ContrastColors, Document, Fill, HighlightStrength, Opacity, PointF,
    RectF, RedactMode, RedactStrength, Shape, ShapeEntry, ShapeId, SpotlightDim, Style,
    areas_outside, arrow_head, dimmed_areas, line_points, step_numbers,
};
pub use drag::{Drag, Press, Start, text_reopened_at};
pub use history::{Change, Command, CommandError, CopiedShape, Cropping, History, Restack};
pub use image::{Base, BgraImage, ImageError, RgbaImage};
pub use keys::{
    Activity, KeyAction, LineStep, TextKey, action_for_key, closes_window, tooltip_text,
};
pub use line_draft::LineDraft;
pub use look::{Look, Property, PropertyError};
pub use looks::Looks;
pub use options_menu::{OptionsEntry, OptionsItem, Picked, options_menu};
pub use policy::{
    POLICY_KEY, Policy, PolicyProblem, PolicySetting, PolicyValue, Saving, SavingOff,
};
pub use screen::{DisplayHandle, Monitor, Point, Rect, first_holding};
pub use selection::{
    BoxHandle, Handle, box_handle_at, box_handles, handles, hits, moved, resized, resized_box,
    shape_at,
};
pub use settings::{
    AfterCapture, CaptureDisplaySize, Hotkey, HotkeyAction, HotkeyRefusal, Hotkeys, IgnoreRefusal,
    IgnoredWords, Key, MAX_SETTINGS_BYTES, Modifiers, SaveFormat, Settings, SettingsProblem,
    ToolbarPosition,
};
pub use settings_change::{Applied, SettingsNotice, SettingsSaveError, settings_notice};
pub use spelling::{Fix, Flagged, Misspelling};
pub use startup::{StartupEntryError, run_command, starts};
pub use step::Step;
pub use strip::{ColorControl, ColorValue, Hsv, Setting, TypedValue, Warning, groups_that_fit};
pub use text::{
    Alignment, BoxSize, GlyphMask, GlyphMaskError, Horizontal, INTER, INTER_ASCENT, INTER_DESCENT,
    INTER_UNITS_PER_EM, LINE_HEIGHT, Label, TextBlock, TextBlockError, TextMasks, Vertical,
    baseline, text_on,
};
pub use text_edit::{
    BoxPress, CaretMove, LineMove, LinePosition, TextEdit, TextEditError, TextFrame, TextOrigin,
    commit_text,
};
pub use timer::Timer;
pub use tool::{ShownTools, Tool, ToolGroup};
pub use toolbar::{TabDirection, Toolbar, ToolbarControl};
pub use window_pick::{Pick, Pickable, next_window, picked};
