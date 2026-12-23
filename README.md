<p align="center">
  <img src="assets/social-preview.png" width="840" alt="Flickmark: a small, fast screenshot and markup tool for Windows 11. One portable exe, no installer, no network code. Beside it, the editor with its shape menu open over a captured web page.">
</p>

<p align="center">
  <a href="https://github.com/IconRunner05/flickmark/actions/workflows/ci.yml"><img src="https://github.com/IconRunner05/flickmark/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="#licence"><img src="https://img.shields.io/badge/licence-MIT%20or%20Apache--2.0-blue" alt="Licence: MIT or Apache-2.0"></a>
  <img src="https://img.shields.io/badge/Windows%2011-22H2%2B%20x64-0A84FF" alt="Windows 11 22H2 or later, x64">
</p>

Flickmark is the screenshot tool I wanted on Windows and couldn't find. Press a key, drag a
box around what you want, draw an arrow or blur out a password, and it's on your clipboard.
It's one small exe with no installer. No admin rights needed, no network code at all.

I built it for myself to see how far I could take Rust and GPUI and it turned out to be 
something I use almost every day. Figured I'd share this with others in case it's useful 
to anyone else who could be looking for the same thing.

## Why I built it

I frequently need to take quick screenshots and make markups on potentially sensitive 
information: financial information, client documents, chat logs, and design documents,
and I needed a way to quickly and securely add markups in near real-time, and nothing else
on the market had the blend of speed, UX, and security-focused ethos that I was looking for.

Most screenshot tools have picked up upload services, plugins, scripting, and ways for other
programs to drive them. Those can be occasionally useful, but extras like that are where security 
bugs tend to turn up, and they're why some IT departments (quite reasonably!) won't approve them. 
That's why all Flickmark does is capture, let you mark up the capture, and save (to a file or clipboard). 
Everything else is kept out on purpose.

There's no account, no telemetry, no update check and no history of what you've captured. 
Pixels stay in memory only until you copy or save, and Flickmark intentionally zeroes that memory before 
it gives it back to Windows (just in case Windows forgets to wipe it before handing that memory
to something else). Blur and pixelate aren't overlays; they replace the pixels for real. 
A saved image doesn't leave the original sitting underneath.

Another key requirement I had when building this was for it to "stay out of the way". 
Far too many apps fail to respect my system, and I tried to stay quite aggressive with size here.
It sits in the tray using almost no CPU and under 25 MB of memory, and the capture overlay has a 
strict budget of <100 ms from when I press the hotkey.

That said, neither you (nor your security review team) should need to simply take my word for that. 
Each of those promises has a check in CI that fails the build if it breaks; and I've tried to 
list each of them under [How I keep it honest](#how-i-keep-it-honest).

## What it does

<p align="center">
  <img src="docs/screenshots/editor-markup.png" width="800" alt="The Flickmark editor with a captured web page marked up: a redacted address bar, a rectangle, a spotlight, numbered steps, an arrow and a highlight, each labelled with a speech bubble">
</p>

You can capture a region, a window, a whole monitor or the last region again, from a hotkey,
the tray or the capture panel. I didn't want there to be separate "modes" like MacOS, so if you
click once on a window it'll auto-size the capture to that region, or drag-to-select a specific area.
Once you have the region defined, press "C" to copy straight to clipboard, "S" to save as a file,
or "E" to open the Editor. The screen freezes while you choose, so menus and tooltips stay put.
Afterwards a thumbnail pops up in the corner: click it to edit, drag it straight into another app, 
or ignore it and it'll slide away.

The editor has all the basic markup tools you should need: arrows, lines, rectangles, ellipses, a pen, 
text, speech bubbles, numbered steps, a highlighter, a spotlight, crop, and blur or pixelate for 
anything private. Shapes stay editable until you copy or save, everything can be undone, and text 
boxes are spell-checked by Windows' own spell checker. Images save as PNG, JPG or BMP, named from the 
date and time, and a save never overwrites unless you tell it to.

It follows light and dark mode, and it supports high-contrast themes, Narrator, and the
keyboard, at any display scale and across several monitors. If you manage other people's
PCs, Group Policy can turn saving off, pin the save folder or force PNG.

## Install

This is a "single executable program" (old-school) so Installing doesn't really apply, but
here's how to get set up:

Download `flickmark-X.Y.Z-x64.exe` from the
[latest release](https://github.com/IconRunner05/flickmark/releases), put it wherever you like
(a `Tools` folder, a USB stick, wherever you want) and run it. It goes to the tray and waits for 
a hotkey. If you want it running whenever you sign in, turn on **Start with Windows** in its settings.

I haven't got code signing in place yet (see [Code signing policy](#code-signing-policy)), so
SmartScreen will probably warn you the first time. This is normal the first time (I'm not making 
money off this and am not spending my own money to pay the code signing cartel here) 
Choose **More info**, then **Run anyway** to tell Windows it's OK.
In order to double check that your download really came from this repository's build first,
see [Checking a download](SECURITY.md#checking-a-download).

I use [Semantic Versioning](https://semver.org/): a new middle number means new features, a
new last number means fixes only. [CHANGELOG.md](CHANGELOG.md) has what changed in each
release, and the settings window shows which version you're on.

## Use

### Hotkeys

| Hotkey | Captures |
| --- | --- |
| PrtSc | A region you select |
| Alt+PrtSc | A window |
| Ctrl+PrtSc | The monitor under the pointer |
| Shift+PrtSc | The last region again, with no overlay |
| Ctrl+Shift+5 | Opens the capture panel: mode, countdown and options |

**NOTE:** Windows 11 normally gives PrtSc to the Snipping Tool. While that is on, Flickmark uses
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

Misspelled words in an open text box get a wavy underline. Right-click one (or press Shift+F10
or the Menu key with the caret on it) for suggestions, or to ignore it. Ignored words live in
the settings file, and you can clear them in Settings. The checking is done by Windows, on
your PC, and the text doesn't go anywhere else.

### Quitting

Exit is in the tray menu. If you quit while a copy or save is still going, Flickmark waits for
it instead of throwing your picture away. After three seconds it asks whether you want to quit
anyway, and shows a progress bar that only moves when work actually gets done, so you can tell
a slow network drive from a stuck one. **Keep waiting** quits on its own once it's finished;
**Quit anyway** stops the save and deletes the half-written file.

## Settings

<img src="docs/screenshots/settings.png" width="320" align="right" alt="The Flickmark settings window: after-capture action, toolbar position, thumbnail time, show captures at, start with Windows, save folder and format, ignored words, and the five hotkeys">

Settings is in the tray menu. It saves as you go, to `flickmark.toml`:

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

Uninstalling should always be just as easy as installing, and Flickmark leaves very little behind:

1. If **Start with Windows** is on, turn it off in Settings.
2. Exit from the tray menu.
3. Delete `flickmark.exe`.
4. Delete `%APPDATA%\Flickmark`, or the `flickmark.toml` next to the exe if you ran it
   portably. (You'll only find a `flickmark.log` there if you started it with `--log`.)

Screenshots stay wherever you saved them. Windows keeps a couple of records of its own (I can't
help that): Recent items for files saved through Save As and an entry for the tray icon, and 
those clear the same way as for any other program. If a save was ever cut off by a crash or a 
power loss, there may be a file ending in `.partial` plus a number in your save folder; 
if so, that's perfectly safe to delete.

## How I keep it honest

Everything I've claimed above is checked on Windows in GitHub Actions, on every pull request
and every release. A release only gets published from a run where all of these passed, and
the exe you download is the same file the checks scanned.

### Privacy

- CI reads the list of Windows functions the release exe imports. The build fails if it links
  a network library (`ws2_32`, `winhttp`, `wininet`), anything that starts another program
  (`CreateProcess`, `ShellExecute`, `WinExec`), or the call that moves your mouse pointer.
- `cargo deny` bans HTTP, TLS and async networking crates, so one can't sneak in as a
  dependency of a dependency.
- The only file Flickmark reads is its own settings file. It has a size limit, and the tests
  throw corrupt, truncated and random input at it.

### Your screenshots

- A test checks that a saved image holds the redacted pixels and not the original ones.
- The release build frees and moves memory, then reads it back. If anything other than zeros
  comes back, the run fails. (A bit paranoid, but it was easy enough to bake in.)
- Every block of memory big enough to hold a screenshot is registered so Windows leaves it out
  of crash reports while it's in use. If Windows refuses one, the run fails.
- There are no temp files and no history. [docs/security.md](docs/security.md) lists every
  file and registry value Flickmark touches.

### Your hardware

CI starts the release exe and measures it. GitHub's machines are way slower than a typical PC, so
two of the limits get some slack there, but otherwise it has to stay within these:

| Budget | Limit |
| --- | --- |
| Tray ready after start | 300 ms |
| Memory at idle | 25 MB working set |
| CPU at idle | under 1% of one core |
| Size of `flickmark.exe` | 15 MB |
| Capture overlay on screen after the hotkey | 100 ms, slowest of 20 tries bar one (150 ms allowed on the runner) |
| Copy of a 4K region | 150 ms, the middle of five tries (225 ms allowed on the runner) |
| Private memory 10 s after the last capture closes | 10 MB |

Captures are also tested at display scales from 100% to 175%, and across two monitors set to
different scales.

### The exe itself

- Flickmark never loads a DLL from its own folder. CI drops a fake copy of every DLL it loads
  by name next to the release exe, starts it, and fails if any of them gets loaded.
- The exe has to have ASLR, DEP, Control Flow Guard and CET shadow stack compatibility turned
  on, link the C runtime statically, and contain no paths from the machine that built it.
- `unsafe` Rust is only allowed in the one crate that talks to Windows, and every block has to
  say why it's sound. All other crates forbid it outright.
- Code that only exists for the test probes can't be switched on in the exe that ships.
- The ARM64 build has to compile, so it's ready when I get to it.

### Dependencies and downloads

- `cargo deny` and `cargo audit` check every dependency's licence, source and known
  vulnerabilities.
- Each release comes with `SHA256SUMS`, a CycloneDX SBOM and a GitHub build-provenance
  attestation.

## For IT administrators

Each release includes `Flickmark.admx` and `Flickmark.adml`. Copy them to
`C:\Windows\PolicyDefinitions` (the `.adml` goes in `en-US`) or your central store. The policies
under **Flickmark** can pin the save folder, allow copying only, force PNG, or keep the settings
window closed, and they're read from `HKLM\SOFTWARE\Policies\Flickmark`.

If you're reviewing Flickmark before allowing it, [docs/security.md](docs/security.md) lists
everything the exe reads, writes and accepts, what Windows itself does inside the process,
and which check or test backs each claim. If you have any questions or if there's anything
that would help you in the review, feel free to post an Issue and I'll do my best to support.)

## Building from source

[ARCHITECTURE.md](ARCHITECTURE.md) covers how the code is laid out, what I'm defending against
and how to build and test it. Release builds only ever come from GitHub Actions on
`windows-latest`.

## Security

If you find a vulnerability, please tell me privately as [SECURITY.md](SECURITY.md) describes,
rather than in a public issue. (This is so bad actors don't read the issue and capitalize on it.)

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
