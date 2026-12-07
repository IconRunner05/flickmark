# Changelog

Notable changes in each release. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## 1.0.0 (2026-12-07)

The first release. Flickmark is a screenshot and markup tool for Windows 11, in one portable
exe with no installer, no admin rights and no network access. This build is not code-signed
yet, so Windows SmartScreen asks before the first run; it is marked as a pre-release until
signed builds are in place.

- Capture a region, a window, a full screen or the last region from a hotkey, the tray or
  the capture panel, with an optional countdown. The screen freezes while you choose.
- After a capture, show the toolbar, copy at once or open the editor. In the toolbar, C
  copies, S saves and Shift+S opens Save As. The toolbar sits at the bottom or the top of the
  screen and follows the pointer to whichever monitor it is on.
- A thumbnail follows each capture, to copy it, save it, drag it into another program or
  open it in the editor.
- Mark up with arrows, lines, rectangles, ellipses, text, numbered steps, speech bubbles,
  the highlighter, the spotlight and crop. Shapes stay editable, and every step can be undone.
  Text can have a box behind it; filled shapes, text boxes, speech bubbles and numbered steps
  have an opacity slider. Ctrl-drag a shape to drag out a copy; Ctrl+C and Ctrl+V copy and
  paste a selected shape.
- The editor's menus and panels blur the screenshot behind them, so their text stays easy to
  read.
- Redaction pixelates or blurs and is destructive: a copied or saved image holds the redacted
  pixels, not what was under them.
- Copy to the clipboard or save to a folder you choose, with a file name from the date and
  time. A save never overwrites a file unless you say so.
- Settings cover what happens after a capture, the toolbar's position, the thumbnail, starting
  with Windows, the save folder and format, and hotkeys, in one window that changes them at
  once. It shows the version and links to the source code and the issues page, which you copy
  into your browser: Flickmark never starts another program. A `flickmark.toml` beside the
  exe makes it portable.
- Group Policy can turn saving off, tie it to one folder or fix its format.
- Works with high-contrast themes, Narrator and the keyboard, at any display scale and across
  several monitors.
- Writes no temp files and keeps no capture history.

Flickmark was developed as Cleanshot. Settings from Cleanshot builds are not carried over: set
them again, and turn Start with Windows off in the old build before removing it.
