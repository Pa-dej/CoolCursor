# Cursor capture and overlay

[The overlay](../src/platform.rs) calls [GetCursorInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getcursorinfo) with the size of the structure in `cbSize`. [GetIconInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-geticoninfo) returns the hotspot and bitmap handles. Release each bitmap with `DeleteObject` after use. For a monochrome cursor, [ICONINFO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-iconinfo) stores both masks in `hbmMask`. Divide its height by two.

[DrawIconEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-drawiconex) uses alpha or the AND and XOR masks with `DI_NORMAL`. Call [GdiFlush before reading DIB pixels](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-createdibsection). Drawing on black and white backgrounds lets CoolCursor recover the opacity of each pixel. XOR inversion depends on the background, so the overlay approximates inverted pixels with translucent gray.

Ribbon, Kitty and Strobe use the visible center of the cursor. The renderer ignores weak shadows and selects the solid pixel closest to the alpha-weighted center. Windows still uses the original hotspot for clicks.

[UpdateLayeredWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow) updates the whole window. CoolCursor limits the window to the trail bounds. [AC_SRC_ALPHA](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-blendfunction) requires 32-bit pixels with premultiplied color channels. Multiply each channel by its alpha and divide by 255. Set `SourceConstantAlpha` to 255 to preserve per-pixel opacity.

The [build script](../build.rs) renders the [pointer SVG](../assets/pointer-jelly-fill.svg) into two Windows icon groups. Explorer uses the first group. The tray checks `SystemUsesLightTheme` on startup and when Windows announces a theme change.
