<div align="center">
  <img src="assets/readme/banner.svg" alt="CoolCursor by padej_ — Motion blur and cursor trails for Windows" width="900">
</div>

CoolCursor adds motion blur and trails to the Windows pointer so you can follow fast movements across the screen. The overlay lets clicks through and leaves the system cursor and its click position unchanged.

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/kitty-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/kitty-light.svg">
    <img src="assets/readme/kitty-light.svg" width="900" alt="Kitty leaves no trail during slow movement. A fast sweep draws a tapered trail that catches up with the pointer.">
  </picture>
  <br>
  <sub>Kitty · Bibata Modern Ice · 12 px in 16 ms · 240 ms decay · 6 px width · 100% intensity</sub>
</div>

## Features

- Choose from six effects. Phosphor fades each cursor impression in place. Classic Motion Blur redraws the trail every frame. Ribbon draws a tapered line.
- Use Monkey Motion Blur for a short, soft trailing edge. Kitty follows fast turns, and Strobe shows speed through the spacing between marks.
- Double-click the tray icon to toggle the effect. The icon turns white on a dark taskbar and light blue on a light taskbar.
- Pause trails in full-screen apps or start CoolCursor with Windows.

## Quick Start

On Windows 10 or 11, install Rust with the `x86_64-pc-windows-msvc` toolchain, the MSVC linker and the Windows SDK. From the repository root, run this command in PowerShell.

```powershell
cargo run --release --locked
```

A pointer icon appears in the system tray. Move the mouse to see the default Phosphor effect. Right-click the icon and choose **Mode** to try another effect.

You can run `target\release\CoolCursor.exe` directly without installation or administrator privileges. Choose **Exit** in the tray menu to restore Windows pointer trails if CoolCursor disabled them.

## Documentation

- [Settings and defaults](docs/settings.md)
- [Cursor capture and overlay](docs/win32.md)
- [How Kitty follows curves and Strobe shows speed](docs/strobe.md)
- [The kitty terminal cursor trail that inspired Kitty mode](https://sw.kovidgoyal.net/kitty/conf/#opt-kitty.cursor_trail)

## Configuration

Choose **Open settings.json** in the tray menu to open `%APPDATA%\CoolCursor\settings.json`. Exit CoolCursor before editing, then save and relaunch. Set `TrailColor` and `TrailWidth` to change the ribbon, Kitty trail and Strobe marks. The default color is `#E6F0FF`.

| To change | Tray setting | Starting point |
| --- | --- | --- |
| How often Kitty appears | Movement threshold per 16 ms | Raise 20 px to 32 px for larger jumps |
| How quickly Kitty catches up | Kitty decay | Lower 180 ms to 120 ms |
| Distance between Strobe marks | Mark interval | Try 8 ms for a denser trail or 24 ms for wider gaps |
| Monkey blur length | Monkey strength | Start at 50% and adjust up to 300% |
| Frame rate | Frame rate | Auto uses the highest display refresh rate, limited to 60–360 Hz |
| A gap behind the pointer | Latency compensation | Auto predicts one frame ahead in Phosphor, Classic Motion Blur and Ribbon |

By default, **Pause in full screen** includes borderless windows and browsers in F11 mode. Choose **Exclusive Direct3D only** or **Never** to keep the effect in more apps. Exclusive full-screen games, the Start menu and system panels can cover the overlay. Animated cursors use their first frame.

## Architecture

The [tray](src/tray.rs) sends [settings](src/settings.rs) to the rendering thread. The [overlay](src/platform.rs) polls the cursor about once per millisecond. The [renderer](src/renderer.rs) builds the selected effect and sends only its bounding rectangle to Windows through `UpdateLayeredWindow`.

The [build script](build.rs) generates the Windows icon resources from the [pointer SVG](assets/pointer-jelly-fill.svg).

### Checks

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Close CoolCursor before running the desktop test. It launches the app with temporary settings, checks window styles, toggles the effect and exits.

```powershell
cargo test --release --locked --test desktop -- --ignored
```

## License

CoolCursor uses the [MIT License](LICENSE).
