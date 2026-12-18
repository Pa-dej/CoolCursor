use std::{
    fs,
    process::{Child, Command},
    ptr::null,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{Foundation::HWND, UI::WindowsAndMessaging::*},
    core::{PCWSTR, w},
};

struct App(Child);

#[test]
fn both_taskbar_themes_have_icon_resources() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{Foundation::FreeLibrary, System::LibraryLoader::*};
    let path: Vec<_> = std::ffi::OsStr::new(env!("CARGO_BIN_EXE_CoolCursor"))
        .encode_wide()
        .chain([0])
        .collect();
    // SAFETY: map the built executable as data only. LoadImageW creates
    // owned icons which are released before unloading the resources.
    unsafe {
        let module = LoadLibraryExW(
            path.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE,
        );
        assert!(!module.is_null());
        for id in [101usize, 102] {
            for size in [16, 32, 256] {
                let handle = LoadImageW(module, id as PCWSTR, IMAGE_ICON, size, size, 0);
                assert!(!handle.is_null(), "missing icon group {id} at {size}px");
                DestroyIcon(handle);
            }
        }
        FreeLibrary(module);
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn until<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "desktop operation timed out"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
#[ignore = "requires Explorer and no running CoolCursor"]
fn toggle_and_quit() {
    let profile = std::env::current_dir()
        .unwrap()
        .join("target")
        .join(format!("desktop-{}", std::process::id()));
    let dir = profile.join("CoolCursor");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.json");
    fs::write(
        &file,
        r#"{"DisableWindowsTrails":false,"Enabled":false,"Mode":"Monkey","MonkeyStrength":150}"#,
    )
    .unwrap();
    let mut app = App(Command::new(env!("CARGO_BIN_EXE_CoolCursor"))
        .env("APPDATA", profile)
        .spawn()
        .unwrap());
    let window = |class: PCWSTR| -> HWND {
        until(|| {
            let mut owner = 0;
            // SAFETY: class is a static wide string. Only return our child's windows.
            unsafe {
                let hwnd = FindWindowW(class, null());
                GetWindowThreadProcessId(hwnd, &mut owner);
                (owner == app.0.id()).then_some(hwnd)
            }
        })
    };
    let tray = window(w!("CoolCursor.Tray"));
    let render = window(w!("CoolCursor.Render"));
    let required = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
    // SAFETY: these handles belong to the test app. The callback carries no pointers.
    unsafe {
        assert_eq!(
            GetWindowLongW(render, GWL_EXSTYLE) as u32 & required,
            required
        );
        assert_ne!(PostMessageW(tray, WM_THEMECHANGED, 0, 0), 0);
        assert_ne!(
            PostMessageW(tray, WM_APP + 1, 1, WM_LBUTTONDBLCLK as isize),
            0
        );
    }
    until(|| {
        let value: serde_json_lenient::Value =
            serde_json_lenient::from_slice(&fs::read(&file).ok()?).ok()?;
        (value["Enabled"] == true
            && value["DisableWindowsTrails"] == false
            && value["Mode"] == "Monkey"
            && value["MonkeyStrength"] == 150)
            .then_some(())
    });
    // SAFETY: request normal shutdown via the child's tray message loop.
    unsafe {
        assert_ne!(PostMessageW(tray, WM_CLOSE, 0, 0), 0);
    }
    assert!(until(|| app.0.try_wait().unwrap()).success());
}
