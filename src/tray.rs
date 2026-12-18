//! Windows notification icon and popup menu. Only this thread owns these handles.
use crate::settings::{FullscreenPause, Mode, Settings};
use std::{
    io,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::mpsc::Sender,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("CoolCursor");
const NOTIFY: u32 = WM_APP + 1;
const EVENT: u32 = WM_APP + 3;
const REFRESH: u32 = WM_APP + 2;

fn autostart() -> bool {
    // SAFETY: Query only the type and size of a named HKCU value.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(),
            null_mut(),
            &mut 0,
        ) == ERROR_SUCCESS
    }
}

fn toggle_autostart() {
    // SAFETY: Both names and the quoted executable path include a UTF-16 terminator.
    unsafe {
        if autostart() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        } else if let Ok(path) = std::env::current_exe() {
            let command: Vec<u16> = [34]
                .into_iter()
                .chain(path.as_os_str().encode_wide())
                .chain([34, 0])
                .collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            );
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Toggle,
    Smooth,
    Mode(Mode),
    Duration(i32),
    Intensity(i32),
    MonkeyStrength(i32),
    KittyThreshold(i32),
    KittyDecay(i32),
    StrobeInterval(i32),
    Spacing(i32),
    Fps(i32),
    Latency(i32),
    Pause(FullscreenPause),
    Autostart,
    Open,
    Exit,
}

impl Action {
    fn apply(self, s: &mut Settings) {
        match self {
            Self::Toggle => s.enabled = !s.enabled,
            Self::Smooth => s.smoothing = !s.smoothing,
            Self::Mode(mode) => s.mode = mode,
            Self::Duration(ms) => s.duration_ms = ms,
            Self::KittyThreshold(p) => s.kitty_threshold_px = p,
            Self::StrobeInterval(ms) => s.strobe_interval_ms = ms,
            Self::KittyDecay(ms) => s.kitty_decay_ms = ms,
            Self::MonkeyStrength(p) => s.monkey_strength = p,
            Self::Intensity(p) => s.intensity = f64::from(p) / 100.0,
            Self::Spacing(px) => s.spacing_px = px,
            Self::Fps(fps) => s.fps = fps,
            Self::Latency(ms) => s.latency_compensation_ms = f64::from(ms),
            Self::Pause(pause) => s.fullscreen_pause = pause,
            Self::Autostart | Self::Open | Self::Exit => {}
        }
    }
}

#[derive(Default)]
struct Menu(Vec<Action>);

impl Menu {
    fn item(&mut self, parent: HMENU, label: &str, checked: bool, action: Action) {
        self.0.push(action);
        let flags = if checked { MF_CHECKED } else { MF_UNCHECKED };
        let text: Vec<_> = label.encode_utf16().chain([0]).collect();
        // SAFETY: The menu owns a copy of the label. IDs start at one.
        unsafe {
            AppendMenuW(parent, flags, self.0.len(), text.as_ptr());
        }
    }

    fn group(&self, parent: HMENU, label: PCWSTR) -> HMENU {
        // SAFETY: The parent owns each attached submenu. Labels are static strings.
        unsafe {
            let sub = CreatePopupMenu();
            if !sub.is_null() && AppendMenuW(parent, MF_POPUP, sub as usize, label) == 0 {
                DestroyMenu(sub);
                return null_mut();
            }
            sub
        }
    }

    fn choose(mut self, hwnd: HWND, s: &Settings) -> Option<Action> {
        // SAFETY: The calling thread owns hwnd and the menus until DestroyMenu.
        unsafe {
            let root = CreatePopupMenu();
            if root.is_null() {
                return None;
            }
            self.item(root, "Включено", s.enabled, Action::Toggle);
            AppendMenuW(root, MF_SEPARATOR, 0, null());
            let mode = self.group(root, w!("Режим"));
            for (value, label) in [
                (Mode::Phosphor, "Motion blur (фосфор)"),
                (Mode::MotionBlur, "Motion blur (классический)"),
                (Mode::Trail, "Плавный шлейф"),
                (Mode::Monkey, "Monkey Motion Blur"),
                (Mode::Kitty, "Kitty (при рывках)"),
                (Mode::Strobe, "Стробоскоп"),
            ] {
                self.item(mode, label, s.mode == value, Action::Mode(value));
            }
            if s.mode == Mode::Monkey {
                let strength = self.group(root, w!("Интенсивность Monkey"));
                for p in [0, 25, 50, 75, 100, 125, 150, 175, 200, 225, 250, 275, 300] {
                    self.item(
                        strength,
                        &format!("{p} %"),
                        s.monkey_strength == p,
                        Action::MonkeyStrength(p),
                    );
                }
            } else {
                if s.mode == Mode::Strobe {
                    let interval = self.group(root, w!("Интервал меток"));
                    for ms in [8, 12, 16, 20, 24, 32] {
                        self.item(
                            interval,
                            &format!("{ms} мс"),
                            s.strobe_interval_ms == ms,
                            Action::StrobeInterval(ms),
                        );
                    }
                } else if s.mode == Mode::Kitty {
                    let threshold = self.group(root, w!("Порог рывка за 16 мс"));
                    for px in [8, 12, 20, 32, 48, 64] {
                        self.item(
                            threshold,
                            &format!("{px} px"),
                            s.kitty_threshold_px == px,
                            Action::KittyThreshold(px),
                        );
                    }
                    let decay = self.group(root, w!("Затухание Kitty"));
                    for ms in [80, 120, 180, 240, 320, 400] {
                        self.item(
                            decay,
                            &format!("{ms} мс"),
                            s.kitty_decay_ms == ms,
                            Action::KittyDecay(ms),
                        );
                    }
                } else {
                    let dur = self.group(root, w!("Длина шлейфа"));
                    for ms in [50, 70, 90, 120, 160, 220, 300] {
                        self.item(
                            dur,
                            &format!("{ms} мс"),
                            s.duration_ms == ms,
                            Action::Duration(ms),
                        );
                    }
                }
                let intensity = self.group(root, w!("Интенсивность"));
                for p in [25, 40, 60, 80, 100] {
                    self.item(
                        intensity,
                        &format!("{p} %"),
                        (s.intensity * 100.0).round_ties_even() as i32 == p,
                        Action::Intensity(p),
                    );
                }
                if !matches!(s.mode, Mode::Kitty | Mode::Strobe) {
                    let spacing = self.group(root, w!("Плотность blur"));
                    for (px, label) in [
                        (1, "Максимальная (шаг 1 px)"),
                        (2, "Высокая (2 px)"),
                        (4, "Средняя (4 px)"),
                        (8, "Низкая (8 px)"),
                    ] {
                        self.item(spacing, label, s.spacing_px == px, Action::Spacing(px));
                    }
                }
            }
            let fps = self.group(root, w!("Частота кадров"));
            self.item(fps, "Авто (как у монитора)", s.fps == 0, Action::Fps(0));
            for f in [60, 120, 144, 165, 240] {
                self.item(fps, &format!("{f} Гц"), s.fps == f, Action::Fps(f));
            }
            if !matches!(s.mode, Mode::Monkey | Mode::Kitty | Mode::Strobe) {
                self.item(root, "Сглаживание траектории", s.smoothing, Action::Smooth);
                let latency = self.group(root, w!("Компенсация задержки"));
                let current = s.latency_compensation_ms.round_ties_even() as i32;
                self.item(latency, "Выкл", current == 0, Action::Latency(0));
                self.item(latency, "Авто (1 кадр)", current < 0, Action::Latency(-1));
                for ms in [4, 8, 12, 16, 24] {
                    self.item(
                        latency,
                        &format!("{ms} мс"),
                        current == ms,
                        Action::Latency(ms),
                    );
                }
            }
            let pause = self.group(root, w!("Пауза в полноэкранных приложениях"));
            for (value, label) in [
                (
                    FullscreenPause::Any,
                    "Полноэкранное окно в фокусе (рекомендуется)",
                ),
                (FullscreenPause::Exclusive, "Только эксклюзивный D3D"),
                (FullscreenPause::Off, "Никогда"),
            ] {
                self.item(
                    pause,
                    label,
                    s.fullscreen_pause == value,
                    Action::Pause(value),
                );
            }
            AppendMenuW(root, MF_SEPARATOR, 0, null());
            self.item(
                root,
                "Запускать вместе с Windows",
                autostart(),
                Action::Autostart,
            );
            self.item(root, "Открыть settings.json", false, Action::Open);
            AppendMenuW(root, MF_SEPARATOR, 0, null());
            self.item(root, "Выход", false, Action::Exit);
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(
                root,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                0,
                hwnd,
                null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(root);
            self.0.get((id - 1) as usize).copied()
        }
    }
}

fn icon(instance: HINSTANCE) -> HICON {
    // Sample the original seven-point arrow and its blue trail, bottom row first.
    fn arrow(x: i32, y: i32) -> bool {
        if !(0..=20).contains(&y) {
            return false;
        }
        if y <= 12 {
            return x >= 0 && x * 12 <= y * 13;
        }
        (x >= 0 && x <= 17 - y) || ((2 * x - y + 4).abs() <= 3 && x <= 10)
    }
    let mut bitmap = [0u32; 32 * 32];
    let mut mask = [0xffu8; 128];
    for y in 0..32 {
        for x in 0..32 {
            let mut pixel = 0;
            for i in (1..=4).rev() {
                if arrow(x - 6 + 2 * i, y - 6 - i) {
                    let a = 40 + (4 - i as u32) * 35;
                    pixel = a << 24 | (a * 70 / 255) << 16 | (a * 150 / 255) << 8 | a;
                }
            }
            if arrow(x - 8, y - 8) {
                pixel = 0xffffffff;
            } else if [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .into_iter()
                .any(|(dx, dy)| arrow(x - 8 + dx, y - 8 + dy))
            {
                pixel = 0xff000000;
            }
            let offset = ((31 - y) * 32 + x) as usize;
            bitmap[offset] = pixel;
            if pixel != 0 {
                mask[offset / 8] &= !(0x80 >> (offset % 8));
            }
        }
    }
    // SAFETY: Both planes contain exactly 32 aligned rows of 32 pixels.
    unsafe {
        CreateIcon(
            instance,
            32,
            32,
            1,
            32,
            mask.as_ptr(),
            bitmap.as_ptr().cast(),
        )
    }
}

struct Trails(u32);
impl Trails {
    fn suspend(disable: bool) -> Self {
        let mut count = 0u32;
        // SAFETY: GET writes one UINT. SET takes the count directly in uiParam.
        unsafe {
            if disable
                && SystemParametersInfoW(SPI_GETMOUSETRAILS, 0, (&raw mut count).cast(), 0) != 0
                && count > 1
                && SystemParametersInfoW(SPI_SETMOUSETRAILS, 0, null_mut(), 0) != 0
            {
                return Self(count);
            }
        }
        Self(0)
    }
}

impl Drop for Trails {
    fn drop(&mut self) {
        if self.0 > 1 {
            // SAFETY: Restore the value read at startup without changing the profile.
            unsafe {
                SystemParametersInfoW(SPI_SETMOUSETRAILS, self.0, null_mut(), 0);
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Windows supplies hwnd and its message parameters. Queue updates
    // for the outer loop to avoid borrowing Settings from a nested menu loop.
    unsafe {
        match msg {
            NOTIFY => {
                PostMessageW(hwnd, EVENT, w, l);
                0
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_THEMECHANGED => {
                PostMessageW(hwnd, REFRESH, 0, 0);
                0
            }
            WM_CLOSE => {
                PostQuitMessage(0);
                0
            }
            WM_ENDSESSION if w != 0 => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn message_loop(
    mut s: Settings,
    update: Sender<Settings>,
    data: &NOTIFYICONDATAW,
) -> io::Result<()> {
    let _trails = Trails::suspend(s.disable_windows_trails);
    let mut msg = MSG::default();
    loop {
        // SAFETY: The current thread owns the window and dispatches its own queue.
        unsafe {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 => return Ok(()),
                _ => {}
            }
        }
        let action = match msg.message {
            EVENT if msg.lParam as u32 == WM_LBUTTONDBLCLK => Some(Action::Toggle),
            EVENT if msg.lParam as u32 == WM_RBUTTONUP => Menu::default().choose(data.hWnd, &s),
            REFRESH => {
                if update.send(s.clone()).is_err() {
                    return Ok(());
                }
                continue;
            }
            _ => {
                // SAFETY: Forward the message just retrieved from this thread's queue.
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                continue;
            }
        };
        match action {
            None => {}
            Some(Action::Exit) => return Ok(()),
            Some(Action::Autostart) => toggle_autostart(),
            Some(Action::Open) => {
                s.save();
                let path: Vec<_> = Settings::path()
                    .as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect();
                // SAFETY: The file name remains terminated and valid through ShellExecuteW.
                unsafe {
                    ShellExecuteW(
                        data.hWnd,
                        w!("open"),
                        path.as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            Some(action) => {
                action.apply(&mut s);
                s.save();
                if update.send(s.clone()).is_err() {
                    return Ok(());
                }
            }
        }
    }
}

pub fn run(settings: Settings, update: Sender<Settings>) -> io::Result<()> {
    // SAFETY: A hidden top-level window receives broadcasts and shell events.
    // Its class and icon remain valid until the message loop exits.
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: w!("CoolCursor.Tray"),
            lpfnWndProc: Some(wnd_proc),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            NAME,
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            let error = io::Error::last_os_error();
            UnregisterClassW(class.lpszClassName, instance);
            return Err(error);
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: NOTIFY,
            hIcon: icon(instance),
            ..Default::default()
        };
        let tip = "CoolCursor";
        for (i, c) in tip.encode_utf16().enumerate() {
            data.szTip[i] = c;
        }
        let result = if data.hIcon.is_null() || Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            Err(io::Error::other(
                "Could not create the CoolCursor tray icon",
            ))
        } else {
            let result = message_loop(settings, update, &data);
            Shell_NotifyIconW(NIM_DELETE, &data);
            result
        };
        if !data.hIcon.is_null() {
            DestroyIcon(data.hIcon);
        }
        DestroyWindow(hwnd);
        UnregisterClassW(class.lpszClassName, instance);
        result
    }
}
