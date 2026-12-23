<p align="center">
  <img src="assets/social-preview.png" width="840" alt="Flickmark: a small, fast screenshot and markup tool for Windows 11. One portable exe, no installer, no network code. Beside it, the editor with its shape menu open over a captured web page.">
</p>

<p align="center">
  <a href="https://github.com/IconRunner05/flickmark/actions/workflows/ci.yml"><img src="https://github.com/IconRunner05/flickmark/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="#licence"><img src="https://img.shields.io/badge/licence-MIT%20or%20Apache--2.0-blue" alt="Licence: MIT or Apache-2.0"></a>
  <img src="https://img.shields.io/badge/Windows%2011-22H2%2B%20x64-0A84FF" alt="Windows 11 22H2 or later, x64">
</p>

Flickmark takes a screenshot, lets you mark it up, and puts it on the clipboard or in a file.
That is the whole program. Press a key, drag a box, and a few seconds later the picture is
where you need it, with arrows, notes and blurred-out passwords on it.

It is one portable `flickmark.exe`. There is no installer, it needs no admin rights, and it
has no network code at all.

## Why it exists

A screenshot often holds things that matter: a customer's details, an internal dashboard, a
password that was on screen a moment too long. The tool that takes it should be the least
interesting program on your PC.

Many screenshot tools have grown upload services, plugins, external commands and ways for
other programs to talk to them, and those extras are where their security problems tend to
live. They are also why some IT teams won't approve them. Flickmark leaves all of that out.
It does capture, markup and delivery, and every change has to make one of those faster or
clearer without giving an attacker anything new to work with.

## What it believes

- **Your screenshots are yours.** Nothing leaves the PC. There is no account, no telemetry, no
  update check and no capture history. Pixels stay in memory until you copy or save them, and
  memory that held them is wiped when Flickmark lets go of it.
- **Redaction means gone.** A blurred or pixelated area is replaced in every copy and save.
  The original pixels are not hidden underneath, waiting to be peeled back.
- **Your hardware is not ours to spend.** Flickmark sits in the tray using under 1% of one
  core and under 25 MB of memory, and it gets out of the way the moment you are done.
- **Promises are tested, not written.** Each claim on this page is held by a check that fails
  the build when it breaks. [What it is held to](#what-it-is-held-to) lists them.

## What it does

<p align="center">
  <img src="docs/screenshots/editor-markup.png" width="800" alt="The Flickmark editor with a captured web page marked up: a redacted address bar, a rectangle, a spotlight, numbered steps, an arrow and a highlight, each labelled with a speech bubble">
</p>

- **Capture** a region, a window, a whole monitor or the last region again, from a hotkey, the
  tray or the capture panel, with an optional 3, 5 or 10 second countdown. The screen freezes
  while you choose, so menus and tooltips stay put.
- **Thumbnail** after each capture: click it to edit, drag it straight into another app, or let
  it slide away.
- **Mark up** with arrows, lines, rectangles, ellipses, a pen, text, speech bubbles, numbered
  steps, a highlighter, a spotlight and crop. Shapes stay editable until you copy or save, and
  every edit can be undone. Text boxes are spell-checked with Windows' own spell checker.
- **Redact** by pixelating or blurring.
- **Copy or save** as PNG, JPG or BMP. Saves are named from the date and time and never replace
  an existing file unless you say so.
- **Accessible.** Follows light and dark mode, works with high-contrast themes, Narrator and
  the keyboard, at any display scale and across several monitors.
- **Manageable.** Group Policy can turn saving off, fix the save folder or force PNG.

## Install

1. Download `flickmark-X.Y.Z-x64.exe` from the
   [latest release](https://github.com/IconRunner05/flickmark/releases).
2. Put it anywhere you like, for example in a `Tools` folder or on a USB stick, and run it.
   Flickmark sits in the tray, ready for a hotkey.

Releases are not code-signed yet (see [Code signing policy](#code-signing-policy)), so
Windows SmartScreen may warn on the first run. Choose **More info**, then **Run anyway**.
To check that a download is the one this repository built, see
[Checking a download](SECURITY.md#checking-a-download).

To start Flickmark when you sign in, turn on **Start with Windows** in its settings.

Versions follow [Semantic Versioning](https://semver.org/): a new middle number adds features,
a new last number only fixes things. [CHANGELOG.md](CHANGELOG.md) and each release's notes say
what changed, and the settings window shows the version you are running.

## Use

### Hotkeys

| Hotkey | Captures |
| --- | --- |
| PrtSc | A region you select |
| Alt+PrtSc | A window |
| Ctrl+PrtSc | The monitor under the pointer |
| Shift+PrtSc | The last region again, with no overlay |
| Ctrl+Shift+5 | Opens the capture panel: mode, countdown and options |

Windows 11 normally gives PrtSc to the Snipping Tool. While that is on, Flickmark uses
**Ctrl+Shift+4** for a region instead and says so in a tray message. To give PrtSc to
Flickmark, turn off **Use the Print screen key to open screen capture** in Windows Settings >
Accessibility > Keyboard, then restart Flickmark.

Every hotkey can be changed in the settings window. Double-clicking the tray icon also captures
a region.

### Selecting

Drag to select a region, or click to pick the window under the pointer. Then:

| Key | Action |
| --- | --- |
| Drag a handle, or inside | Resize or move the selection |
| Arrows | Nudge the selection 1 px (with Shift: 10 px) |
| C or Enter | Copy |
| S or Ctrl+S | Save |
| Shift+S or Ctrl+Shift+S | Save As |
| E | Open in the editor |
| Esc | Cancel |

The toolbar follows the pointer to whichever monitor it is on. It sits at the bottom of the
screen, or at the top if you choose that in Settings, and moves to the other edge rather than
cover the selection. With **After capture** set to Copy or Open in editor, a region is copied
or opened as soon as you let go of the mouse.

### Editing

<p align="center">
  <img src="docs/screenshots/editor-tool-menu.png" width="800" alt="The Flickmark editor with the shape tool menu open, listing arrow, line, rectangle, ellipse and pen with their keys">
</p>

| Key | Tool |
| --- | --- |
| V | Select, move and resize |
| A, L | Arrow, line (Shift snaps to 45 degrees) |
| R, O | Rectangle, ellipse |
| P | Pen |
| T | Text |
| B | Speech bubble: drag the box to move it, drag the tip to re-point it |
| N | Numbered step |
| H | Highlighter |
| S | Spotlight |
| X | Redact (pixelate or blur) |
| C | Crop (Enter applies, Esc cancels) |

| Key | Action |
| --- | --- |
| Ctrl+C | Copy the selected shape, or the image when nothing is selected |
| Ctrl+V | Paste the copied shape |
| Ctrl+drag | Drag out a copy of a shape |
| Ctrl+S / Ctrl+Shift+S | Save / Save As |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Delete | Delete the selected shape |
| Ctrl+] / Ctrl+[ | Bring forward / send back (with Shift: to front / to back) |
| Ctrl+wheel, Space+drag | Zoom, pan |
| Ctrl+0 / Ctrl+1 | Fit to window / actual size |

Drag with the text tool to make a box the text wraps in, or click for one that grows as you
type. A line or arrow drawn a click at a time bends at each click; Enter, Esc or a
double-click finishes it.

The property strip beside the tools sets colour, stroke, fill and its opacity, shadow, border,
text size, alignment and background, and redaction and spotlight strength. Each tool remembers
its own look, across restarts too.

<p align="center">
  <img src="docs/screenshots/editor-colour-picker.png" width="800" alt="The colour picker open from the property strip, with a hex field, a From image button and a palette">
</p>

While a text box is open, misspelled words get a wavy underline. Right-click one, or press
Shift+F10 or the Menu key with the caret on it, for suggestions or **Ignore**. Ignored words
are kept in the settings file, and **Clear ignored words** in Settings forgets them. The
checking is done by Windows on your PC; the text goes nowhere else.

### Quitting

Choose **Exit** from the tray menu. If a copy or save is still running, Flickmark waits for it
rather than lose your picture. After three seconds it asks whether to quit anyway, with a
progress bar that moves only as the work gets done, so you can tell a slow save from a stuck
one. **Keep waiting** quits by itself once the work lands. **Quit anyway** stops it and removes
the half-written file.

## Settings

<img src="docs/screenshots/settings.png" width="320" align="right" alt="The Flickmark settings window: after-capture action, toolbar position, thumbnail time, show captures at, start with Windows, save folder and format, ignored words, and the five hotkeys">

Open **Settings** from the tray menu. Changes are kept at once in `flickmark.toml`:

- `%APPDATA%\Flickmark\flickmark.toml` normally, or
- `flickmark.toml` beside `flickmark.exe`, if one is there. Put an empty file there to run
  Flickmark portably, for example from a USB stick. A file there that Windows marks as
  downloaded from the internet is ignored until you choose **Unblock** in its Properties.

**Show captures at** decides what 100% means in the editor: the size the capture had on the
screen it came from, or one capture pixel to each screen pixel.

The file can also be edited by hand while Flickmark is closed:

```toml
save_folder = 'D:\Screenshots'          # default: Pictures\Screenshots
save_format = "png"                     # png, jpg or bmp
after_capture = "toolbar"               # toolbar, copy, or editor
toolbar_position = "bottom"             # bottom or top
show_thumbnail = true
thumbnail_ms = 5000                     # 1000 to 60000
capture_display_size = "on_screen"      # on_screen or actual_pixels
show_pointer = false
remember_last_selection = false

[hotkeys]
region = "PrtSc"
last_region = "Shift+PrtSc"
full_screen = "Ctrl+PrtSc"
window = "Alt+PrtSc"
capture_panel = "Ctrl+Shift+5"
```

A hotkey is any of `Ctrl`, `Alt`, `Shift` and `Win`, then one key (`A`-`Z`, `0`-`9`,
`F1`-`F24` or `PrtSc`), joined by `+`. A value Flickmark cannot use falls back to its default,
and a tray message names it.

## Removing it

Flickmark keeps very little, and all of it is easy to find:

1. If **Start with Windows** is on, turn it off in Settings.
2. Choose **Exit** from the tray menu.
3. Delete `flickmark.exe`.
4. Delete `%APPDATA%\Flickmark`, or the `flickmark.toml` beside the exe if you ran it portably.
   A `flickmark.log` is in the same place only if you started it with `--log`.

Your saved screenshots stay where you saved them. Windows keeps its own records of files you
saved through Save As (Recent items) and of the tray icon; those are Windows', and clear with
its usual tools. A save cut off by a crash or power cut can leave a file ending in `.partial` and a
number in the save folder, which is safe to delete.

## What it is held to

Every pull request and every release runs these checks on Windows in GitHub Actions. A release
is published only from a run where all of them passed, and its exe is the very file they
scanned.

**Your privacy**

- The release exe is scanned for what it imports. It fails if it links a network library
  (`ws2_32`, `winhttp`, `wininet`) or any way of starting another program (`CreateProcess`,
  `ShellExecute`, `WinExec`). It also fails if it imports the call that moves the mouse pointer.
- `cargo deny` bans HTTP, TLS and async networking crates from the build, so they cannot come
  in as a dependency of a dependency either.
- The only file Flickmark reads is its own settings file, with a size limit, and tests feed it
  corrupt, truncated and random input.

**Your screenshots**

- A test checks that a saved image holds the redacted pixels, not the captured ones.
- The release build frees and moves memory and reads it back: freed memory must come back as
  zeros.
- Every block large enough to hold a screenshot is registered to be left out of Windows' crash
  reports while it is held. The run fails if Windows refuses one.
- Flickmark writes no temp files and keeps no history; [docs/security.md](docs/security.md)
  lists every file and registry value it touches.

**Your hardware**

The release exe is started on the runner and measured. On GitHub's hosted machines, which are
slower than a typical PC, it must:

| Budget | Limit |
| --- | --- |
| Tray ready after start | 300 ms |
| Memory at idle | 25 MB working set |
| CPU at idle | under 1% of one core |
| Size of `flickmark.exe` | 15 MB |
| Capture overlay on screen after the hotkey | 100 ms, slowest of 20 tries bar one (150 ms allowed on the runner) |
| Copy of a 4K region | 150 ms, the middle of five tries (225 ms allowed on the runner) |
| Private memory 10 s after the last capture closes | 10 MB |

Captures are also tested at 100% to 175% display scale, and across two monitors at different
scales, on a virtual display driver installed at a pinned hash.

**The exe itself**

- No DLL is loaded from the exe's own folder. CI starts the release exe beside a planted copy
  of every DLL it loads by name, and fails if any of them loads.
- The exe must have ASLR, DEP, Control Flow Guard and CET shadow stack compatibility turned on,
  link the C runtime statically, and carry no paths from the machine that built it.
- `unsafe` Rust is allowed in one crate only, the one that talks to Windows, and each block
  must say why it is sound. Every other crate forbids it.
- Code built only for the test probes cannot be turned on in the shipped exe.
- The ARM64 build must compile, so it stays ready.

**What it is built from**

- `cargo deny` and `cargo audit` check every dependency's licence, source and known
  vulnerabilities.
- Each release carries `SHA256SUMS`, a CycloneDX SBOM and a GitHub build-provenance
  attestation.

## For IT administrators

- **Group Policy.** Each release includes `Flickmark.admx` and `Flickmark.adml`. Copy them to
  `C:\Windows\PolicyDefinitions` (the `.adml` into `en-US`) or your central store. The policies
  under **Flickmark** fix the save folder, allow copying only, force PNG, or keep the settings
  window closed. They are read from `HKLM\SOFTWARE\Policies\Flickmark`.
- **Security review.** [docs/security.md](docs/security.md) lists everything the exe reads,
  writes and accepts, what Windows components do inside it, and which check or test holds
  each claim.

## Building from source

See [ARCHITECTURE.md](ARCHITECTURE.md) for the crate layout, the threat model and how to build
and test. Release builds come only from GitHub Actions on `windows-latest`.

## Security

Please report vulnerabilities privately, as [SECURITY.md](SECURITY.md) describes, not in a
public issue.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org). Signing via SignPath Foundation is pending: releases
are unsigned pre-releases until the first signed release.

Team roles:

- Authors and committers: the [repository's contributors](https://github.com/IconRunner05/flickmark/graphs/contributors)
- Reviewers: the [repository's contributors](https://github.com/IconRunner05/flickmark/graphs/contributors).
  A change from anyone outside the team is reviewed by a team member before it is merged.
- Approvers: [IconRunner05](https://github.com/IconRunner05), who approves each release before it is signed.

Only Flickmark's own release exe is signed, and only when GitHub Actions has built it from this
repository by its release workflow.

## Privacy policy

This program will not transfer any information to other networked systems unless specifically
requested by the user or the person installing or operating it.

## Licence

MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).
Third-party assets are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
The screenshots show Wikipedia's [Screenshot](https://en.wikipedia.org/wiki/Screenshot) article,
whose text is available under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
