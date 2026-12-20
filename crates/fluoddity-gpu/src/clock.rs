//! The local time of day, for palettes that follow it
//! (`palette::Kind::TimeOfDay`).

/// The local hour, 0 to 24 (minutes as a fraction); noon when the system
/// cannot say.
pub fn local_hour() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: `time` with a null pointer only returns the time;
        // `localtime_r` writes the broken-down time into `tm`, a zeroed
        // struct we own, and returns null on failure, which is checked.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return 12.0;
            }
            f64::from(tm.tm_hour) + f64::from(tm.tm_min) / 60.0
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: GetLocalTime fills the SYSTEMTIME we own and cannot fail.
        unsafe {
            let mut st = std::mem::zeroed();
            GetLocalTime(&mut st);
            f64::from(st.wHour) + f64::from(st.wMinute) / 60.0
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        12.0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_hour_is_on_the_clock() {
        let h = super::local_hour();
        assert!((0.0..24.0).contains(&h), "{h}");
    }
}
