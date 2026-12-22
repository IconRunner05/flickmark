use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use flickmark_core::{
    Delivered, DeliveryError, Document, Output, RgbaImage, SaveFormat, Saving, Settings,
};
use flickmark_render::{
    Flattened, Format, clipboard_bitmap_size, encode, flatten, write_clipboard_bitmap,
};
use flickmark_win::clipboard::{ClipboardBitmap, copy_image};
use flickmark_win::log::LogFailure;
use flickmark_win::save::{self, FolderError, SaveError, Stamp, Template};
use flickmark_win::text;
use flickmark_win::thumbnail::Dragged;

/// The name Save gives a capture. `main` forces it at start-up, so a template with a
/// field it does not know stops Flickmark there, not at a save.
pub(crate) static FILE_NAME_TEMPLATE: LazyLock<Template> = LazyLock::new(|| {
    Template::parse("Screenshot {date} {time}").expect("the file-name template's fields are known")
});

/// Flattens `document`, redaction included, and copies it or saves it in the
/// configured folder and format. The overlay and the editor both finish here.
/// A save the organisation's policy turns off is refused before anything is drawn.
/// What Windows said of a failure goes to `log`.
pub(crate) fn deliver(
    output: Output,
    document: &Document,
    settings: &Settings,
    saving: &Saving,
    log: LogFailure,
) -> Result<Delivered, DeliveryError> {
    prepare(output, document, settings, saving, log).and_then(|ready| land(ready, log))
}

/// A delivery with everything but the clipboard done: the copy's two encodings, waiting
/// for the UI thread, or the saved file.
pub(crate) enum Ready {
    Copy {
        bitmap: ClipboardBitmap,
        png: Vec<u8>,
    },
    Saved(PathBuf),
}

/// What [`deliver`] does before the clipboard: the flatten, the encodings and, for Save, the
/// file write. It needs no window, so it runs on a worker thread.
pub(crate) fn prepare(
    output: Output,
    document: &Document,
    settings: &Settings,
    saving: &Saving,
    log: LogFailure,
) -> Result<Ready, DeliveryError> {
    if let (Output::Save, Saving::Off(off)) = (output, saving) {
        return Err(DeliveryError::SavingOff(*off));
    }
    let image = flattened(document, log)?;
    match output {
        Output::Copy => Ok(Ready::Copy {
            bitmap: clipboard_bitmap(&image, log)?,
            png: encode(&image, Format::Png).map_err(|error| from_render(&error, log))?,
        }),
        Output::Save => {
            let (format, extension) = encoding(settings.save_format);
            let bytes = encode(&image, format).map_err(|error| from_render(&error, log))?;
            let folder = save::save_folder(settings.save_folder.as_deref())
                .map_err(|error| from_folder(error, log))?;
            save::save(
                &folder,
                &FILE_NAME_TEMPLATE,
                Stamp::now(),
                extension,
                &bytes,
                log,
            )
            .map(Ready::Saved)
            .map_err(|error| from_save(error, &folder, log))
        }
    }
}

/// Finishes a [`prepare`]d delivery on the UI thread, which owns the clipboard.
pub(crate) fn land(ready: Ready, log: LogFailure) -> Result<Delivered, DeliveryError> {
    match ready {
        Ready::Copy { bitmap, png } => {
            copy_image(bitmap, &png, log).map_err(|cause| {
                log("clipboard not_copied", &cause);
                DeliveryError::ClipboardBusy
            })?;
            Ok(Delivered::Copied)
        }
        Ready::Saved(path) => Ok(Delivered::Saved(path)),
    }
}

/// Deliveries finished on a worker, landed on the UI thread in the order they were asked
/// for, so a later capture's copy never lands under an earlier one's.
#[derive(Default)]
pub(crate) struct DeliveryOrder {
    asked: Cell<u64>,
    landed: Cell<u64>,
    waiting: RefCell<BTreeMap<u64, Box<dyn FnOnce()>>>,
    once_all_landed: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl DeliveryOrder {
    /// The place in line of a delivery being asked for now.
    pub(crate) fn ask(&self) -> u64 {
        let place = self.asked.get();
        self.asked.set(place + 1);
        place
    }

    /// Lands the delivery at `place` once every earlier one has landed, and every later one
    /// that was waiting on it.
    pub(crate) fn arrived(&self, place: u64, land: Box<dyn FnOnce()>) {
        self.waiting.borrow_mut().insert(place, land);
        loop {
            let next = self.landed.get();
            let Some(land) = self.waiting.borrow_mut().remove(&next) else {
                break;
            };
            self.landed.set(next + 1);
            land();
        }
        if self.all_landed() {
            let then = self.once_all_landed.borrow_mut().take();
            if let Some(then) = then {
                then();
            }
        }
    }

    /// Runs `then` now if every delivery asked for has landed, or else once the last of them
    /// lands.
    pub(crate) fn once_all_landed(&self, then: Box<dyn FnOnce()>) {
        if self.all_landed() {
            then();
        } else {
            *self.once_all_landed.borrow_mut() = Some(then);
        }
    }

    fn all_landed(&self) -> bool {
        self.landed.get() == self.asked.get()
    }
}

/// What a drag from the thumbnail offers: `image` as a PNG named as Save names one,
/// and as the clipboard's bitmap, made in memory. What Windows said of a failure goes
/// to `log`.
pub(crate) fn dragged(image: &Arc<RgbaImage>, log: LogFailure) -> Result<Dragged, DeliveryError> {
    let image = flattened(&Document::new(Arc::clone(image)), log)?;
    Ok(Dragged {
        name: offered_name("png"),
        png: encode(&image, Format::Png).map_err(|error| from_render(&error, log))?,
        bitmap: encode(&image, Format::ClipboardBitmap)
            .map_err(|error| from_render(&error, log))?,
    })
}

/// `image` as the packed `CF_DIBV5` a copy puts on the clipboard, written in the block the
/// clipboard takes.
fn clipboard_bitmap(image: &Flattened, log: LogFailure) -> Result<ClipboardBitmap, DeliveryError> {
    let size = clipboard_bitmap_size(image).map_err(|error| from_render(&error, log))?;
    let mut bitmap = ClipboardBitmap::zeroed(size).map_err(|cause| {
        log("clipboard_bitmap not_allocated", &cause);
        DeliveryError::ImageNotMade
    })?;
    write_clipboard_bitmap(image, bitmap.bytes_mut()).map_err(|error| from_render(&error, log))?;
    Ok(bitmap)
}

fn flattened(document: &Document, log: LogFailure) -> Result<Flattened, DeliveryError> {
    let masks = text::masks(document).map_err(|cause| {
        log("text not_drawn", &cause);
        DeliveryError::TextNotDrawn
    })?;
    flatten(document, &masks).map_err(|error| from_render(&error, log))
}

fn encoding(format: SaveFormat) -> (Format, &'static str) {
    match format {
        SaveFormat::Png => (Format::Png, "png"),
        SaveFormat::Jpg => (Format::Jpeg, "jpg"),
        SaveFormat::Bmp => (Format::Bmp, "bmp"),
    }
}

/// The folder Save As opens on and the name it offers, Save's own at this moment,
/// or why the organisation's policy opens no dialog.
pub(crate) fn save_as_start(
    settings: &Settings,
    saving: &Saving,
) -> Result<(PathBuf, String), DeliveryError> {
    if let Saving::Off(off) = saving {
        return Err(DeliveryError::SavingOff(*off));
    }
    // A folder that cannot be named leaves the dialog on its own default; the user picks one
    // there, and a save into it reports its own failure.
    let folder = save::save_folder(settings.save_folder.as_deref()).unwrap_or_default();
    let (_, extension) = encoding(settings.save_format);
    Ok((folder, offered_name(extension)))
}

fn offered_name(extension: &str) -> String {
    save::offered_name(&FILE_NAME_TEMPLATE, Stamp::now(), extension)
        .unwrap_or_else(|error| panic!("the file-name template expands to a safe name: {error}"))
}

/// Flattens `document` and writes it to `path`, the name the user confirmed in
/// Save As, replacing a file there. The extension picks the format; any other name is written
/// in the configured format, under exactly that name. The organisation's policy may refuse it:
/// when saving is off, or for a path outside the policy's folder. What Windows said of
/// a failure goes to `log`.
pub(crate) fn save_to(
    path: &Path,
    document: &Document,
    settings: &Settings,
    saving: &Saving,
    log: LogFailure,
) -> Result<Delivered, DeliveryError> {
    match saving {
        Saving::Off(off) => return Err(DeliveryError::SavingOff(*off)),
        Saving::Allowed {
            folder: Some(folder),
            ..
        } if !save::is_inside(path, Path::new(folder)) => {
            return Err(DeliveryError::OutsidePolicyFolder {
                folder: folder.clone(),
            });
        }
        Saving::Allowed { .. } => {}
    }
    let image = flattened(document, log)?;
    let typed = path
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(SaveFormat::from_extension);
    let (format, _) = encoding(saving.format(typed, settings.save_format));
    let bytes = encode(&image, format).map_err(|error| from_render(&error, log))?;
    let folder = path.parent().unwrap_or(path);
    match save::replace(path, &bytes, log) {
        Ok(()) => Ok(Delivered::Saved(path.to_owned())),
        Err(SaveError::Write(cause)) => {
            log("save not_written", &cause);
            Err(DeliveryError::NotWritten {
                folder: folder.to_owned(),
            })
        }
        Err(error @ (SaveError::UnsafeName(_) | SaveError::NoFreeName(_))) => {
            log("save not_written", &error);
            Err(DeliveryError::NotWritten {
                folder: folder.to_owned(),
            })
        }
    }
}

fn from_render(error: &flickmark_render::Error, log: LogFailure) -> DeliveryError {
    match error {
        &flickmark_render::Error::TooLarge { width, height } => {
            DeliveryError::TooLarge { width, height }
        }
        flickmark_render::Error::MissingTextMask(_) => DeliveryError::TextNotDrawn,
        flickmark_render::Error::Output(_) | flickmark_render::Error::Encode(_) => {
            log("image not_made", error);
            DeliveryError::ImageNotMade
        }
        flickmark_render::Error::CropOutsideImage(_) => {
            panic!("core's SetCrop keeps the crop inside the image: {error}")
        }
    }
}

fn from_folder(error: FolderError, log: LogFailure) -> DeliveryError {
    match error {
        FolderError::NoFolder(cause) => {
            log("save_folder not_known", &cause);
            DeliveryError::NoSaveFolder
        }
        FolderError::RelativeFolder(configured) => DeliveryError::SaveFolderNotFull { configured },
    }
}

fn from_save(error: SaveError, folder: &Path, log: LogFailure) -> DeliveryError {
    match error {
        SaveError::NoFreeName(name) => DeliveryError::NoFreeName { name },
        SaveError::Write(cause) => {
            log("save not_written", &cause);
            DeliveryError::NotWritten {
                folder: folder.to_owned(),
            }
        }
        SaveError::UnsafeName(_) => {
            panic!("the file-name template expands to a safe name: {error}")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use flickmark_core::{
        Color, Command, History, PointF, RectF, RedactMode, RedactStrength, RgbaImage, Shape,
        Style, TextBlock,
    };

    use flickmark_core::SavingOff;

    use super::*;

    #[test]
    fn an_image_render_cannot_make_is_a_failure_the_user_is_told_and_the_log_names() {
        let pixels_short = RgbaImage::new(2, 2, vec![0; 3]).expect_err("3 bytes are not 2x2");
        let logged = std::cell::RefCell::new(Vec::new());
        let outcome = from_render(
            &flickmark_render::Error::Output(pixels_short),
            &|kind, _| {
                logged.borrow_mut().push(kind);
            },
        );
        assert!(
            matches!(outcome, DeliveryError::ImageNotMade),
            "{outcome:?}"
        );
        assert_eq!(*logged.borrow(), ["image not_made"]);
    }

    #[test]
    fn deliveries_land_in_the_order_they_were_asked_for_whatever_order_they_finish_in() {
        let delivery_order = DeliveryOrder::default();
        let landed = std::rc::Rc::new(RefCell::new(Vec::new()));
        let places: Vec<u64> = (0..3).map(|_| delivery_order.ask()).collect();
        for place in [places[2], places[0], places[1]] {
            let into = std::rc::Rc::clone(&landed);
            delivery_order.arrived(place, Box::new(move || into.borrow_mut().push(place)));
            if place == places[2] {
                assert!(
                    landed.borrow().is_empty(),
                    "the last one waits for the first two"
                );
            }
        }
        assert_eq!(*landed.borrow(), places);
    }

    #[test]
    fn what_waits_for_every_delivery_runs_only_once_the_last_one_lands() {
        let delivery_order = DeliveryOrder::default();
        let ran = std::rc::Rc::new(Cell::new(0));
        let counted = std::rc::Rc::clone(&ran);
        let places: Vec<u64> = (0..2).map(|_| delivery_order.ask()).collect();
        delivery_order.once_all_landed(Box::new(move || counted.set(counted.get() + 1)));
        delivery_order.arrived(places[1], Box::new(|| {}));
        assert_eq!(ran.get(), 0, "it ran with the first delivery still out");
        delivery_order.arrived(places[0], Box::new(|| {}));
        assert_eq!(ran.get(), 1, "it did not run once both had landed");
        let counted = std::rc::Rc::clone(&ran);
        delivery_order.once_all_landed(Box::new(move || counted.set(counted.get() + 1)));
        assert_eq!(ran.get(), 2, "with nothing out it did not run at once");
    }

    const NO_POLICY: Saving = Saving::Allowed {
        folder: None,
        png_only: false,
    };

    fn redacted_document() -> Document {
        let pixels = (0..=255u8)
            .flat_map(|i| [i.wrapping_mul(37), 0, 255, 255])
            .collect();
        let image = RgbaImage::new(16, 16, pixels).expect("16x16 RGBA");
        let mut history = History::new(Document::new(Arc::new(image)));
        history
            .apply(Command::Add {
                shape: Shape::Redact {
                    rect: RectF {
                        x: 0.0,
                        y: 0.0,
                        width: 16.0,
                        height: 16.0,
                    },
                    mode: RedactMode::Pixelate,
                    strength: RedactStrength::FINE,
                },
                style: Style::new(
                    Color {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 255,
                    },
                    1.0,
                ),
            })
            .expect("the redaction is added");
        history.document().clone()
    }

    fn settings_saving_to(folder: &str) -> Settings {
        Settings {
            save_folder: Some(folder.to_owned()),
            save_format: SaveFormat::Bmp,
            ..Settings::default()
        }
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "the copy budget is for the release build: cargo test --release -p flickmark-app a_4k_region_copy"
    )]
    fn a_4k_region_copy_prints_its_median_for_the_budget_judge() {
        let (width, height) = (3840, 2160);
        let pixels = (0..height)
            .flat_map(|y: u32| {
                (0..width).flat_map(move |x: u32| {
                    let [x0, y0] = [x.to_le_bytes()[0], y.to_le_bytes()[0]];
                    [x0, y0, x0 ^ y0, 255]
                })
            })
            .collect();
        let image = RgbaImage::new(width, height, pixels).expect("3840x2160 RGBA");
        let document = Document::new(Arc::new(image));
        let mut copies: Vec<Duration> = (0..5)
            .map(|_| {
                let started = Instant::now();
                let copied = deliver(
                    Output::Copy,
                    &document,
                    &Settings::default(),
                    &NO_POLICY,
                    &|_, _| {},
                );
                assert_eq!(copied, Ok(Delivered::Copied));
                started.elapsed()
            })
            .collect();
        copies.sort();
        let median = copies[2];
        // flickmark-fieldtest --budgets --copy judges this line.
        println!("perf copy median_us={} all={copies:?}", median.as_micros());
    }

    #[test]
    fn a_copy_readies_the_redacted_document_as_the_bitmap_a_drag_offers() {
        let document = redacted_document();
        let expected = encode(
            &flattened(&document, &|_, _| {}).expect("flattened"),
            Format::ClipboardBitmap,
        )
        .expect("the clipboard's bitmap");
        let ready = prepare(
            Output::Copy,
            &document,
            &Settings::default(),
            &NO_POLICY,
            &|_, _| {},
        );
        let Ok(Ready::Copy { mut bitmap, .. }) = ready else {
            panic!("a copy is made ready");
        };
        assert_eq!(bitmap.bytes_mut(), expected);
    }

    #[test]
    fn a_drag_offers_the_capture_as_a_png_named_as_save_names_one_and_as_a_bitmap() {
        let image = Arc::new(RgbaImage::new(4, 2, vec![200; 4 * 2 * 4]).expect("4x2 RGBA"));
        let offered = dragged(&image, &|_, _| {}).expect("the drag's formats are made");
        assert!(offered.name.starts_with("Screenshot "), "{}", offered.name);
        assert_eq!(
            Path::new(&offered.name).extension(),
            Some("png".as_ref()),
            "{}",
            offered.name
        );
        assert!(offered.png.starts_with(b"\x89PNG"), "the PNG's signature");
        let expected = encode(
            &flattened(&Document::new(image), &|_, _| {}).expect("flattened"),
            Format::ClipboardBitmap,
        )
        .expect("the clipboard's bitmap");
        assert_eq!(offered.bitmap, expected);
    }

    #[test]
    fn save_as_picks_the_format_from_the_typed_extension_and_replaces_the_file() {
        let folder = std::env::temp_dir().join(format!("flickmark-save-as-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the test folder is created");
        let document = redacted_document();
        let settings = settings_saving_to(folder.to_str().expect("a UTF-8 temp path"));
        let typed = folder.join("Shot.JPG");
        std::fs::write(&typed, b"old").expect("the file to replace is written");
        let bare = folder.join("Shot");
        let saved = [&typed, &bare].map(|path| {
            assert_eq!(
                save_to(path, &document, &settings, &NO_POLICY, &|_, _| {}),
                Ok(Delivered::Saved(path.clone()))
            );
            std::fs::read(path).expect("the saved file is readable")
        });
        std::fs::remove_dir_all(&folder).expect("the test folder is removable");
        assert!(
            saved[0].starts_with(&[0xFF, 0xD8]),
            "Shot.JPG is not a JPEG"
        );
        assert!(
            saved[1].starts_with(b"BM"),
            "Shot is not the configured BMP"
        );
    }

    #[test]
    fn a_save_as_path_with_no_file_name_is_reported_not_fatal() {
        let folder = std::env::temp_dir();
        let settings = settings_saving_to(folder.to_str().expect("a UTF-8 temp path"));
        assert_eq!(
            save_to(
                &folder.join(".."),
                &redacted_document(),
                &settings,
                &NO_POLICY,
                &|_, _| {}
            ),
            Err(DeliveryError::NotWritten { folder })
        );
    }

    #[test]
    fn a_saved_capture_holds_the_redacted_pixels_not_the_capture() {
        let folder = std::env::temp_dir().join(format!("flickmark-deliver-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the test folder is created");
        let document = redacted_document();
        let settings = settings_saving_to(folder.to_str().expect("a UTF-8 temp path"));
        let Ok(Delivered::Saved(path)) =
            deliver(Output::Save, &document, &settings, &NO_POLICY, &|_, _| {})
        else {
            panic!("the save did not deliver a file");
        };
        let written = std::fs::read(&path).expect("the saved file is readable");
        std::fs::remove_dir_all(&folder).expect("the test folder is removable");
        let masks = text::masks(&document).expect("the document has no text to draw");
        let flattened = flatten(&document, &masks).expect("the document flattens");
        assert_eq!(written, encode(&flattened, Format::Bmp).expect("encodes"));
        assert_ne!(flattened.image().pixels(), document.base().pixels());
    }

    #[test]
    fn a_saved_document_holds_its_text_drawn_by_directwrite() {
        let folder = std::env::temp_dir().join(format!("flickmark-text-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the test folder is created");
        let image = RgbaImage::new(64, 40, vec![255; 64 * 40 * 4]).expect("64x40 RGBA");
        let mut history = History::new(Document::new(Arc::new(image)));
        let block = TextBlock::new(PointF { x: 4.0, y: 4.0 }, "Hg".to_owned(), 24.0, 1.0)
            .expect("a positive size and a measured width");
        history
            .apply(Command::Add {
                shape: Shape::Text(block),
                style: Style::new(
                    Color {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 255,
                    },
                    1.0,
                ),
            })
            .expect("the text is added");
        let document = history.document().clone();
        let settings = settings_saving_to(folder.to_str().expect("a UTF-8 temp path"));
        let saved = deliver(Output::Save, &document, &settings, &NO_POLICY, &|_, _| {});
        let written = match &saved {
            Ok(Delivered::Saved(path)) => std::fs::read(path).ok(),
            _ => None,
        };
        std::fs::remove_dir_all(&folder).expect("the test folder is removable");
        let masks = text::masks(&document).expect("DirectWrite draws Hg");
        let flattened = flatten(&document, &masks).expect("the document flattens");
        assert_eq!(
            written,
            Some(encode(&flattened, Format::Bmp).expect("encodes")),
            "{saved:?}"
        );
        assert_ne!(
            flattened.image().pixels(),
            document.base().pixels(),
            "the text left the image white"
        );
    }

    #[test]
    fn each_save_failure_names_what_the_user_can_fix() {
        let document = redacted_document();
        assert_eq!(
            deliver(
                Output::Save,
                &document,
                &settings_saving_to("Shots"),
                &NO_POLICY,
                &|_, _| {}
            ),
            Err(DeliveryError::SaveFolderNotFull {
                configured: "Shots".to_owned()
            })
        );
        let missing =
            std::env::temp_dir().join(format!("flickmark-missing-{}", std::process::id()));
        let settings = settings_saving_to(missing.to_str().expect("a UTF-8 temp path"));
        assert_eq!(
            deliver(Output::Save, &document, &settings, &NO_POLICY, &|_, _| {}),
            Err(DeliveryError::NotWritten { folder: missing })
        );
    }

    #[test]
    fn policy_refuses_saves_when_saving_is_off_or_outside_its_folder_and_forces_png() {
        let document = redacted_document();
        let folder =
            std::env::temp_dir().join(format!("flickmark-policy-saves-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the test folder is created");
        let settings = settings_saving_to(folder.to_str().expect("a UTF-8 temp path"));
        let off = Saving::Off(SavingOff::ClipboardOnly);
        assert_eq!(
            deliver(Output::Save, &document, &settings, &off, &|_, _| {}),
            Err(DeliveryError::SavingOff(SavingOff::ClipboardOnly))
        );
        assert_eq!(
            save_as_start(&settings, &off),
            Err(DeliveryError::SavingOff(SavingOff::ClipboardOnly))
        );
        let inside = folder.join("inside.png");
        assert_eq!(
            save_to(&inside, &document, &settings, &off, &|_, _| {}),
            Err(DeliveryError::SavingOff(SavingOff::ClipboardOnly))
        );

        let policy_folder = folder.join("Policy");
        let locked = Saving::Allowed {
            folder: Some(
                policy_folder
                    .to_str()
                    .expect("a UTF-8 temp path")
                    .to_owned(),
            ),
            png_only: true,
        };
        assert_eq!(
            save_to(&inside, &document, &settings, &locked, &|_, _| {}),
            Err(DeliveryError::OutsidePolicyFolder {
                folder: policy_folder
                    .to_str()
                    .expect("a UTF-8 temp path")
                    .to_owned()
            })
        );
        assert!(!inside.exists(), "a refused save writes nothing");
        std::fs::create_dir_all(&policy_folder).expect("the policy folder is created");
        let allowed = policy_folder.join("allowed.jpg");
        assert_eq!(
            save_to(&allowed, &document, &settings, &locked, &|_, _| {}),
            Ok(Delivered::Saved(allowed.clone()))
        );
        let written = std::fs::read(&allowed).expect("the saved file is readable");
        assert!(
            written.starts_with(b"\x89PNG"),
            "ForcePng writes PNG whatever the name"
        );
        std::fs::remove_dir_all(&folder).expect("the test folder is removable");
    }
}
