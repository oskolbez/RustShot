# RustShot

A fast, local Lightshot-style screenshot tool for Windows: capture a screen
region with a global hotkey, annotate it (pencil, line, arrow, rectangle,
marker, text), copy it to the clipboard, save it as PNG, print it, recognize
QR codes, and run reverse image searches. RustShot runs from the system tray
and works offline — network access is used only when you explicitly choose a
search service in the overlay.

## Features

- Region, full-screen, and active-window screenshots via global hotkeys
- Annotation tools: pencil, line, arrow, rectangle, marker, and text
- Copy to clipboard, save as PNG, and print directly from the overlay
- QR code recognition
- Reverse image search (Yandex Images, Google Lens, Bing, SauceNAO,
  trace.moe, IQDB) — only on explicit user action, see
  [Privacy](#reverse-image-search-privacy)
- Runs from the system tray; starting a second instance forwards to the
  running process instead of creating a duplicate

## Default hotkeys

| Action | Shortcut |
|---|---|
| Screenshot of a region | `PrintScreen` |
| Screenshot of the entire screen (quick-save PNG) | `Shift+PrintScreen` |
| Screenshot of the active window | `Alt+PrintScreen` |

Hotkeys can be reassigned in the overlay: select a region → click the
"gear" button → click a row → press the new shortcut. `Del` disables a
shortcut, and the "Default" button restores all three defaults.

The overlay also supports `Ctrl+C` (copy), `Ctrl+S` (save), `Ctrl+P` (print),
`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` (undo/redo), `Ctrl+Q` (QR recognition),
and `Ctrl+A` (select the whole screen). The mouse wheel changes stroke
width / font size, and `Esc` closes layers one by one.

Launching a second instance while RustShot is already running does not create
a duplicate; it opens region capture in the existing process.

## Configuration and data

- Config: `%APPDATA%\RustShot\config.json` (save folder, last color, stroke
  width, font size, hotkeys, optional freeimage.host API key).
- Screenshots are saved to `%USERPROFILE%\Pictures\Screenshots` by default.
- The freeimage.host API key can also be set via the `RUSTSHOT_FREEIMAGE_KEY`
  environment variable (it takes precedence over the config file). The key is
  never baked into the binary.
- Auto-start is enabled via the "Start with Windows" item in the tray menu
  (the `RustShot` entry in `HKCU\...\Run`).

Values edited manually outside reasonable ranges are normalized on load
(stroke width 1–24, font size 10–72; an empty path and duplicate hotkeys are
fixed), and corrupted JSON falls back to the defaults.

## Installation

Build the release binary and place `rustshot.exe` wherever you run it from,
for example:

```powershell
cargo +stable-x86_64-pc-windows-gnullvm build --release --offline
Copy-Item target\release\rustshot.exe C:\Programs\RustShot\rustshot.exe
```

No extra DLLs are required: only system libraries and the UCRT. WebView2 is
not used.

## Build

```powershell
cargo +stable-x86_64-pc-windows-gnullvm build --release --offline
cargo +stable-x86_64-pc-windows-gnullvm test --offline
```

The `stable-x86_64-pc-windows-gnullvm` toolchain is required. The icon and
version info are embedded by `build.rs` via `llvm-windres`/`windres` when a
resource compiler is available; without one, the build continues without
resources.

## Reverse image search (privacy)

Network traffic occurs only after you explicitly choose a service in the
overlay (Yandex Images, Google Lens, Bing, SauceNAO, trace.moe, IQDB). The
image is uploaded to freeimage.host (an API key is required) or, if no key is
configured or that upload fails, to litterbox.catbox.moe (a temporary link,
valid for 1 hour), after which the search service page is opened.

## License

MIT — see [LICENSE](LICENSE).

## Disclaimer

RustShot is an independent open-source project inspired by Lightshot; it is
not affiliated with or endorsed by Skillbrains/Lightshot.
