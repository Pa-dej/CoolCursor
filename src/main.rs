#![windows_subsystem = "windows"]
mod monkey;
mod platform;
mod renderer;
mod settings;
mod tray;

use platform::Overlay;
use renderer::Renderer;
use settings::Settings;
use std::{
    io,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::Threading::CreateMutexW,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};

fn frame_ms(s: &Settings) -> f64 {
    let hz = if s.fps == 0 {
        platform::refresh_rate()
    } else {
        s.fps as u32
    };
    1000.0 / hz.max(30) as f64
}

fn draw(mut overlay: Overlay, mut settings: Settings, updates: Receiver<Settings>) {
    let mut renderer = Renderer::default();
    let mut frame = frame_ms(&settings);
    let start = Instant::now();
    let mut next = 0.0;
    let mut tracking = false;
    while overlay.pump() {
        match updates.try_recv() {
            Ok(s) => {
                settings = s;
                frame = frame_ms(&settings);
                renderer = Renderer::default();
                overlay.hide();
                tracking = false;
                next = 0.0;
            }
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        let now = start.elapsed().as_secs_f64() * 1000.0;
        if settings.enabled
            && let Some((x, y, sprite)) = overlay.poll(settings.fullscreen_pause)
        {
            tracking = true;
            renderer.sample(x, y, now);
            if now >= next {
                if let Some(f) = renderer.render(now, frame, &settings, sprite) {
                    overlay.present(f.x, f.y, f.w, f.h, f.pixels);
                    if settings.mode == settings::Mode::Software {
                        overlay.replace_pointer();
                    }
                } else if settings.mode == settings::Mode::Software {
                    overlay.finish_motion();
                } else {
                    overlay.hide();
                }
                next += frame;
                if now - next > 4.0 * frame {
                    next = now + frame;
                }
            }
            thread::sleep(Duration::from_millis(1));
        } else {
            if tracking {
                overlay.hide();
                renderer = Renderer::default();
                tracking = false;
            }
            next = now;
            thread::sleep(Duration::from_millis(if settings.enabled { 8 } else { 50 }));
        }
    }
}

fn run() -> io::Result<()> {
    let settings = Settings::load();
    let initial = settings.clone();
    let (send, updates) = mpsc::channel();
    let (ready, started) = mpsc::sync_channel(1);
    let worker =
        thread::Builder::new()
            .name("overlay".into())
            .spawn(move || match Overlay::new() {
                Ok(overlay) => {
                    if ready.send(Ok(())).is_ok() {
                        draw(overlay, initial, updates);
                    }
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            })?;
    started.recv().map_err(io::Error::other)??;
    let result = tray::run(settings, send);
    worker
        .join()
        .map_err(|_| io::Error::other("Ошибка потока отрисовки"))?;
    result
}

fn message(text: &str, style: u32) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: both strings remain NUL-terminated and live during the synchronous call.
    unsafe {
        MessageBoxW(null_mut(), text.as_ptr(), w!("CoolCursor"), style);
    }
}

fn main() {
    // SAFETY: initialize DPI before creating any windows. The mutex has default security
    // and no initial owner. Keep its only local handle until both threads finish.
    let (mutex, status) = unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let handle = CreateMutexW(null(), 0, w!("Local\\CoolCursor.SingleInstance"));
        (handle, GetLastError())
    };
    if mutex.is_null() {
        message(
            &io::Error::from_raw_os_error(status as i32).to_string(),
            MB_ICONERROR,
        );
        return;
    }
    if status == ERROR_ALREADY_EXISTS {
        message(
            "CoolCursor уже запущен. Проверь значок в трее.",
            MB_ICONINFORMATION,
        );
    } else if let Err(e) = run() {
        message(&e.to_string(), MB_ICONERROR);
    }
    // SAFETY: the successful CreateMutexW call above returned this handle.
    unsafe {
        CloseHandle(mutex);
    }
}
