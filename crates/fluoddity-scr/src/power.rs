//! Whether the displays are switched off. A screensaver keeps running after
//! the monitors go to sleep, and drawing then is wasted work. On Windows a
//! small thread with a message-only window subscribes to the console's
//! display state and keeps the answer in [`displays_off`]; elsewhere it is
//! always `false` (the macOS saver's display link stops by itself).

use std::sync::atomic::{AtomicBool, Ordering};

static OFF: AtomicBool = AtomicBool::new(false);

/// Whether the displays are switched off now.
pub fn displays_off() -> bool {
    OFF.load(Ordering::Relaxed)
}

/// Start watching the displays' power state (once, at start).
#[cfg(windows)]
pub fn watch() {
    let started = std::thread::Builder::new()
        .name("fluoddity-power".into())
        .spawn(windows::run);
    if let Err(e) = started {
        tracing::warn!(error = %e, "could not watch the displays' power");
    }
}

/// Start watching the displays' power state (nothing to do here).
#[cfg(not(windows))]
pub fn watch() {}

#[cfg(windows)]
mod windows {
    use std::sync::atomic::Ordering;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Power::{
        POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    };
    use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DispatchMessageW,
        GetMessageW, HWND_MESSAGE, MSG, PBT_POWERSETTINGCHANGE, RegisterClassW, TranslateMessage,
        WM_POWERBROADCAST, WNDCLASSW,
    };

    use super::OFF;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_POWERBROADCAST && wparam == PBT_POWERSETTINGCHANGE as usize && lparam != 0 {
            let p = lparam as *const POWERBROADCAST_SETTING;
            // SAFETY: for PBT_POWERSETTINGCHANGE, lparam points at a
            // POWERBROADCAST_SETTING header (the setting's GUID and the
            // data's length), its data following; the fields are read
            // through the pointer, unaligned, before any is trusted.
            let (guid, length) = unsafe {
                (
                    (&raw const (*p).PowerSetting).read_unaligned(),
                    (&raw const (*p).DataLength).read_unaligned(),
                )
            };
            let display = GUID_CONSOLE_DISPLAY_STATE;
            if (guid.data1, guid.data2, guid.data3, guid.data4)
                == (display.data1, display.data2, display.data3, display.data4)
                && length >= 1
            {
                // SAFETY: the data is at least one byte long (checked).
                let state = unsafe { (&raw const (*p).Data).cast::<u8>().read() };
                // 0 off, 1 on, 2 dimmed.
                let off = state == 0;
                if OFF.swap(off, Ordering::Relaxed) != off {
                    tracing::info!(off, "displays' power changed");
                }
            }
            return 1;
        }
        // SAFETY: forwarding to the default procedure.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub(super) fn run() {
        let class_name = wide("FluoddityPower");
        // SAFETY: a plain query.
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        // SAFETY: a fully initialised class whose name outlives the call.
        if unsafe { RegisterClassW(&class) } == 0 {
            tracing::warn!("could not register the power watcher's window class");
            return;
        }
        // SAFETY: a message-only window of the class registered above.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            tracing::warn!("could not create the power watcher's window");
            return;
        }
        // SAFETY: a live window of this thread and a static GUID.
        let registered = unsafe {
            RegisterPowerSettingNotification(
                hwnd as _,
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        };
        if registered == 0 {
            tracing::warn!("could not subscribe to the displays' power state");
            return;
        }
        tracing::debug!("watching the displays' power state");
        // SAFETY: all zeroes is a valid MSG.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: the classic message loop for this thread's window.
        unsafe {
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
