use crate::settings::FullscreenPause;
use std::{
    cell::Cell,
    collections::HashMap,
    io,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Media::{timeBeginPeriod, timeEndPeriod},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub w: usize,
    pub h: usize,
    pub hot_x: i32,
    pub hot_y: i32,
    pub pixels: Vec<u32>,
    /// Offset from the Windows click hotspot to the visible cursor body.
    pub center_offset: (i32, i32),
}

impl Sprite {
    pub fn from_pixels(
        w: usize,
        h: usize,
        hot_x: i32,
        hot_y: i32,
        pixels: Vec<u32>,
    ) -> Option<Self> {
        if w == 0 || w.checked_mul(h)? != pixels.len() {
            return None;
        }
        let peak = pixels.iter().max()? >> 24;
        if peak < 8 {
            return None;
        }
        // Ignore weak shadows even for cursors whose entire image is translucent.
        let cutoff = peak.div_ceil(2);
        let mut mass = 0u64;
        let (mut sx, mut sy) = (0u64, 0u64);
        for (i, &pixel) in pixels.iter().enumerate() {
            let alpha = pixel >> 24;
            if alpha < cutoff {
                continue;
            }
            let weight = u64::from(alpha);
            mass += weight;
            sx += (i % w) as u64 * weight;
            sy += (i / w) as u64 * weight;
        }
        let cx = sx as f64 / mass as f64;
        let cy = sy as f64 / mass as f64;
        // A concave cursor can have a transparent centroid. Attach the
        // stroke to the closest solid pixel, using the hotspot to break ties.
        let mut best = (f64::INFINITY, f64::INFINITY);
        let mut center_offset = (0, 0);
        for (i, &pixel) in pixels.iter().enumerate() {
            if pixel >> 24 < cutoff {
                continue;
            }
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let offset = (x - hot_x, y - hot_y);
            let rank = (
                (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2),
                (offset.0 as f64).powi(2) + (offset.1 as f64).powi(2),
            );
            if rank < best {
                best = rank;
                center_offset = offset;
            }
        }
        Some(Self {
            w,
            h,
            hot_x,
            hot_y,
            pixels,
            center_offset,
        })
    }
}

struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    data: *mut u32,
    w: usize,
    h: usize,
}

impl Dib {
    fn new(w: usize, h: usize) -> Option<Self> {
        if w == 0 || h == 0 || w.checked_mul(h)? > i32::MAX as usize / 4 {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the top-down DIB has w*h aligned 32-bit pixels. Only this DC selects it.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() || bits.is_null() {
                DeleteDC(dc);
                DeleteObject(bitmap);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                old,
                data: bits.cast(),
                w,
                h,
            })
        }
    }

    fn draw(&mut self, cursor: HCURSOR, background: u8) -> Option<Vec<u32>> {
        // SAFETY: the DIB is exclusively owned here. Initialize each pixel before reading it
        // and finish all GDI writes before copying the memory into Rust.
        unsafe {
            self.data.write_bytes(background, self.w * self.h);
            let ok = DrawIconEx(
                self.dc,
                0,
                0,
                cursor,
                self.w as i32,
                self.h as i32,
                0,
                null_mut(),
                DI_NORMAL,
            );
            if GdiFlush() == 0 || ok == 0 {
                return None;
            }
            Some(std::slice::from_raw_parts(self.data, self.w * self.h).to_vec())
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: restore the original bitmap before deleting the owned one.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn recover_pixel(black: u32, white: u32) -> u32 {
    let [b, g, r, _] = black.to_le_bytes();
    let [wb, wg, wr, _] = white.to_le_bytes();
    let diff = (wb as i32 + wg as i32 + wr as i32 - b as i32 - g as i32 - r as i32) / 3;
    // Inverting pixels cannot be composited independently of the desktop.
    if diff < -8 {
        return 0xc82b2b2b;
    }
    let a = (255 - diff.max(0)) as u8;
    u32::from_le_bytes([b.min(a), g.min(a), r.min(a), a])
}

fn capture(cursor: HCURSOR) -> Option<Sprite> {
    let mut icon = ICONINFO::default();
    let mut bm = BITMAP::default();
    // SAFETY: GetIconInfo returns two owned bitmaps. GetObjectW copies the dimensions
    // before we release both handles. The system owns the cursor itself.
    unsafe {
        if GetIconInfo(cursor, &mut icon) == 0 {
            return None;
        }
        let bitmap = if icon.hbmColor.is_null() {
            icon.hbmMask
        } else {
            icon.hbmColor
        };
        let n = GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut bm).cast());
        for b in [icon.hbmMask, icon.hbmColor] {
            if !b.is_null() {
                DeleteObject(b);
            }
        }
        if n == 0 {
            return None;
        }
    }
    let w = bm.bmWidth;
    let h = if icon.hbmColor.is_null() {
        bm.bmHeight / 2
    } else {
        bm.bmHeight
    };
    if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let mut dib = Dib::new(w, h)?;
    let mut pixels = dib.draw(cursor, 0)?;
    let white = dib.draw(cursor, 255)?;
    for (p, q) in pixels.iter_mut().zip(white) {
        *p = recover_pixel(*p, q);
    }
    Sprite::from_pixels(w, h, icon.xHotspot as i32, icon.yHotspot as i32, pixels)
}

thread_local! {static RESET:Cell<bool>=const{Cell::new(false)};}
const CLASS: *const u16 = w!("CoolCursor.Render");
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => return HTTRANSPARENT as isize,
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => RESET.set(true),
        WM_CLOSE => {
            // SAFETY: posts to the current render thread. Overlay::drop destroys the window.
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: pass the unchanged message from Windows to its default handler.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

pub struct Overlay {
    hwnd: HWND,
    visible: bool,
    next_raise: Instant,
    timer: bool,
    dib: Option<Dib>,
    cache: HashMap<HCURSOR, Option<Sprite>>,
    refresh: Instant,
    pause_mode: Option<FullscreenPause>,
    paused: bool,
    check: Instant,
}

impl Overlay {
    pub fn new() -> io::Result<Self> {
        // SAFETY: the class and title are static UTF-16 strings. No borrowed state crosses
        // into the window procedure. The creating thread owns the window until Drop.
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                CLASS,
                w!("CoolCursor Overlay"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let now = Instant::now();
            Ok(Self {
                hwnd,
                visible: false,
                next_raise: now,
                timer: timeBeginPeriod(1) == 0,
                dib: None,
                cache: HashMap::new(),
                refresh: now,
                pause_mode: None,
                paused: false,
                check: now,
            })
        }
    }
    pub fn pump(&mut self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: messages come from this thread's queue. Dispatch is synchronous.
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return false;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if RESET.replace(false) {
            self.cache.clear();
        }
        true
    }

    pub fn poll(&mut self, pause: FullscreenPause) -> Option<(i32, i32, &Sprite)> {
        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: ci is a writable CURSORINFO with the required size field.
        if unsafe { GetCursorInfo(&mut ci) } == 0
            || ci.flags & CURSOR_SHOWING == 0
            || ci.hCursor.is_null()
        {
            return None;
        }
        let now = Instant::now();
        if Some(pause) != self.pause_mode || now >= self.check {
            self.pause_mode = Some(pause);
            self.paused = fullscreen(self.hwnd, pause);
            self.check = now + Duration::from_millis(250);
        }
        if self.paused {
            return None;
        }
        // A theme change can reuse the handle of an existing cursor.
        if now >= self.refresh {
            self.cache.remove(&ci.hCursor);
            self.refresh = now + Duration::from_millis(500);
        }
        if self.cache.len() >= 48 && !self.cache.contains_key(&ci.hCursor) {
            self.cache.clear();
        }
        let sprite = self
            .cache
            .entry(ci.hCursor)
            .or_insert_with(|| capture(ci.hCursor))
            .as_ref()?;
        Some((ci.ptScreenPos.x, ci.ptScreenPos.y, sprite))
    }

    pub fn present(&mut self, x: i32, y: i32, w: usize, h: usize, pixels: &[u32]) {
        if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|n| n > pixels.len()) {
            self.hide();
            return;
        }
        if self.dib.as_ref().is_none_or(|d| d.w < w || d.h < h) {
            let width = w.saturating_add(63) & !63;
            let height = h.saturating_add(63) & !63;
            self.dib = Dib::new(width, height);
        }
        let Some(d) = self.dib.as_mut() else {
            self.hide();
            return;
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the DIB bounds and input length were checked above. No Win32 call
        // can retain a pointer into the caller's slice. The DC belongs to this thread.
        unsafe {
            GdiFlush();
            for (j, row) in pixels.chunks_exact(w).take(h).enumerate() {
                d.data
                    .add(j * d.w)
                    .copy_from_nonoverlapping(row.as_ptr(), w);
            }
            if UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: w as i32,
                    cy: h as i32,
                },
                d.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                self.hide();
                return;
            }
            if Instant::now() >= self.next_raise {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                self.next_raise = Instant::now() + Duration::from_secs(1);
            }
            if !self.visible {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
        }
    }
    pub fn hide(&mut self) {
        if self.visible {
            // SAFETY: the overlay owns this window on this thread.
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: destroy the window on its original thread and balance timeBeginPeriod.
        unsafe {
            DestroyWindow(self.hwnd);
            if self.timer {
                timeEndPeriod(1);
            }
        }
    }
}

fn fullscreen(overlay: HWND, mode: FullscreenPause) -> bool {
    if mode == FullscreenPause::Off {
        return false;
    }
    // SAFETY: system-owned HWNDs are only queried. Each buffer and size matches its API.
    unsafe {
        let mut state = 0;
        if SHQueryUserNotificationState(&mut state) == 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN {
            return true;
        }
        if mode != FullscreenPause::Any {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg.is_null() || fg == overlay || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }
        let mut name = [0; 64];
        let n = GetClassNameW(fg, name.as_mut_ptr(), name.len() as i32);
        if matches!(
            String::from_utf16_lossy(&name[..n as usize]).as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "ApplicationFrameWindow"
                | "XamlExplorerHostIslandWindow"
        ) {
            return false;
        }
        if GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION {
            return false;
        }
        let mut r = RECT::default();
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowRect(fg, &mut r) == 0
            || GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) == 0
        {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

pub fn refresh_rate() -> u32 {
    let mut hz = 60;
    for i in 0.. {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        let mut dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: each device name is system-provided and null terminated. The output
        // buffers are writable and sized for the requested Win32 structures.
        unsafe {
            if EnumDisplayDevicesW(null(), i, &mut device, 0) == 0 {
                break;
            }
            if device.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0
                && EnumDisplaySettingsW(device.DeviceName.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm)
                    != 0
            {
                hz = hz.max(dm.dmDisplayFrequency);
            }
        }
    }
    hz.min(360)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovers_cursor_alpha() {
        assert_eq!(recover_pixel(0, 0xffffff), 0);
        assert_eq!(recover_pixel(0x123456, 0x123456), 0xff123456);
        assert_eq!(recover_pixel(0x408000, 0xbfff7f), 0x80408000);
        assert_eq!(recover_pixel(0xffffff, 0), 0xc82b2b2b);
    }
    #[test]
    fn captures_system_arrow() {
        // SAFETY: IDC_ARROW names a shared system cursor which Windows owns.
        let arrow = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
        let sprite = capture(arrow).unwrap();
        assert_eq!(sprite.pixels.len(), sprite.w * sprite.h);
        assert!(sprite.pixels.contains(&0));
        let (dx, dy) = sprite.center_offset;
        let x = (sprite.hot_x + dx) as usize;
        let y = (sprite.hot_y + dy) as usize;
        assert!(sprite.pixels[y * sprite.w + x] >> 24 >= 4);
    }

    #[test]
    fn visible_center_ignores_padding_and_shadow() {
        let mut pixels = vec![0; 32 * 32];
        for y in 5..10 {
            for x in 2..5 {
                pixels[y * 32 + x] = 0xff000000;
            }
        }
        pixels[31 * 32 + 31] = 0x40000000;
        let sp = Sprite::from_pixels(32, 32, 2, 5, pixels).unwrap();
        assert_eq!(sp.center_offset, (1, 2));
        assert!(Sprite::from_pixels(4, 4, 0, 0, vec![0; 16]).is_none());
    }

    #[test]
    fn hollow_cursor_anchors_on_a_visible_pixel() {
        let mut pixels = vec![0xffffffff; 9];
        pixels[4] = 0;
        let sp = Sprite::from_pixels(3, 3, 1, 1, pixels).unwrap();
        let (dx, dy) = sp.center_offset;
        assert_eq!(dx.abs() + dy.abs(), 1);
    }

    #[test]
    fn monkey_leaves_system_arrow_transparent_in_all_directions() {
        use crate::renderer::Renderer;
        use crate::settings::{Mode, Settings};
        // SAFETY: the system owns this shared cursor.
        let sprite = capture(unsafe { LoadCursorW(null_mut(), IDC_ARROW) }).unwrap();
        let settings = Settings {
            mode: Mode::Monkey,
            monkey_strength: 300,
            ..Settings::default()
        };
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, 1),
            (1, -1),
            (-1, -1),
        ] {
            let mut r = Renderer::default();
            for t in 0..=5 {
                r.sample(dx * t, dy * t, t as f64);
            }
            let f = r.render(5., 16., &settings, &sprite).unwrap();
            let x = (dx * 5 - sprite.hot_x - f.x) as usize;
            let y = (dy * 5 - sprite.hot_y - f.y) as usize;
            for (i, p) in sprite.pixels.iter().enumerate() {
                if p >> 24 != 0 {
                    assert_eq!(f.pixels[(y + i / sprite.w) * f.w + x + i % sprite.w], 0);
                }
            }
            assert!(f.pixels.iter().any(|p| *p != 0));
        }
    }
}
