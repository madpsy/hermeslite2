//! Windows: one of it for each signed-in user. Another one started has the first open the page; the installer has it
//! stop. (macOS keeps an app to one by itself, and tells it when it's opened again.)

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
    SetEvent, WaitForMultipleObjects,
};

// (Local: the user's own session, elevated or not)
const HERE: &str = r"Local\hl2trx-server";
const OPEN: &str = r"Local\hl2trx-server-open";
const QUIT: &str = r"Local\hl2trx-server-quit";

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn signal(event: &str) -> bool {
    unsafe {
        let e = OpenEventW(EVENT_MODIFY_STATE, 0, wide(event).as_ptr());
        if e.is_null() {
            return false;
        }
        let ok = SetEvent(e) != 0;
        CloseHandle(e);
        ok
    }
}

pub enum Said {
    Open,
    Quit,
}

/// The first: true, and what later ones say is told to `tell` for as long as it runs. Another: false, and the first is
/// told to open the page.
pub fn first(tell: impl Fn(Said) + Send + 'static) -> bool {
    unsafe {
        let m = CreateMutexW(std::ptr::null(), 0, wide(HERE).as_ptr());
        if m.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            signal(OPEN);
            return false;
        }
        // (the mutex is kept until the process ends: that's what says it runs)
        let make = |n: &str| CreateEventW(std::ptr::null(), 0, 0, wide(n).as_ptr()) as usize;
        let events = [make(OPEN), make(QUIT)];
        std::thread::spawn(move || {
            let h = events.map(|e| e as HANDLE);
            loop {
                match WaitForMultipleObjects(2, h.as_ptr(), 0, INFINITE) {
                    WAIT_OBJECT_0 => tell(Said::Open),
                    n if n == WAIT_OBJECT_0 + 1 => tell(Said::Quit),
                    _ => return,
                }
            }
        });
    }
    true
}

/// Has the one that runs stop, and waits until it has. False if it didn't in time.
pub fn quit_running() -> bool {
    signal(QUIT);
    for _ in 0..300 {
        unsafe {
            let m = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(HERE).as_ptr());
            if m.is_null() {
                return true;
            }
            CloseHandle(m);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}
