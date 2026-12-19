//! Whether the machine can spare a smoother frame rate right now (Auto, see
//! `fluoddity_core::pace`): on battery, in a power-saving mode, warm, or busy
//! with other work, it cannot, and the frame rate stays light (a screen
//! saver first). Asked at most every [`EVERY`], the answer cached in
//! between. After Matrix Dreams' `machine` (the author's own, MIT).

use std::time::{Duration, Instant};

/// How often the machine is asked.
pub const EVERY: Duration = Duration::from_secs(5);
/// Share of the processors in use above which the machine counts as busy.
pub const BUSY: f64 = 0.35;

/// The machine's state, asked now and then.
#[derive(Debug, Default)]
pub struct Machine {
    checked: Option<Instant>,
    constrained: bool,
    /// Idle and total processor time at the last check (Windows and
    /// macOS).
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    cpu: Option<(u64, u64)>,
}

impl Machine {
    /// Not asked yet: counts as constrained until the first answer.
    pub fn new() -> Self {
        Machine {
            constrained: true,
            ..Machine::default()
        }
    }

    /// Whether the frame rate should stay light because of the machine's state.
    pub fn constrained(&mut self) -> bool {
        let now = Instant::now();
        if self.checked.is_some_and(|t| now.duration_since(t) < EVERY) {
            return self.constrained;
        }
        let first = self.checked.is_none();
        self.checked = Some(now);
        let reason = platform::reason(self);
        if first || reason.is_some() != self.constrained {
            tracing::info!(reason = reason.unwrap_or("none"), "machine state");
        }
        self.constrained = reason.is_some();
        self.constrained
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{CStr, c_char, c_void};

    use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};

    use super::{BUSY, Machine};

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> *const c_void;
        fn IOPSGetProvidingPowerSourceType(snapshot: *const c_void) -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFStringGetCString(
            string: *const c_void,
            buffer: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
    }

    // Ours: processor time from the kernel's tick counters, where Matrix
    // Dreams read the load average. macOS counts waiting threads in the
    // load average: a quiet Mac (82 % idle) read 7.2 on 8 cores, "busy",
    // and Auto never reached 60.
    unsafe extern "C" {
        static mach_task_self_: u32;
        fn mach_host_self() -> u32;
        fn host_statistics(host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32;
        fn mach_port_deallocate(task: u32, name: u32) -> i32;
    }

    /// `HOST_CPU_LOAD_INFO`: ticks in user, system, idle and nice.
    const HOST_CPU_LOAD_INFO: i32 = 3;
    /// `CPU_STATE_IDLE`.
    const IDLE: usize = 2;

    /// `kCFStringEncodingUTF8`.
    const UTF8: u32 = 0x0800_0100;

    pub(super) fn reason(machine: &mut Machine) -> Option<&'static str> {
        let info = NSProcessInfo::processInfo();
        if info.isLowPowerModeEnabled() {
            return Some("low power mode");
        }
        // Ours: warm already counts ("fair", where the fans start; Matrix
        // Dreams waits for "serious"): the owner heard the fans at 60.
        if info.thermalState().0 >= NSProcessInfoThermalState::Fair.0 {
            return Some("warm");
        }
        if on_battery() {
            return Some("on battery");
        }
        if busy_share(machine) > BUSY {
            return Some("busy");
        }
        None
    }

    /// Whether the power comes from a battery.
    fn on_battery() -> bool {
        let mut name = [0 as c_char; 64];
        // SAFETY: the snapshot is a CF object we own (Copy rule) and release
        // below; the type is a constant CFString owned by IOKit (Get rule),
        // read into a buffer of the size given before the release.
        unsafe {
            let snapshot = IOPSCopyPowerSourcesInfo();
            if snapshot.is_null() {
                return false;
            }
            let kind = IOPSGetProvidingPowerSourceType(snapshot);
            let read = !kind.is_null()
                && CFStringGetCString(kind, name.as_mut_ptr(), name.len() as isize, UTF8) != 0;
            CFRelease(snapshot);
            read && CStr::from_ptr(name.as_ptr()).to_bytes() == b"Battery Power"
        }
    }

    /// Share of processor time in use since the last check (0 at the
    /// first).
    fn busy_share(machine: &mut Machine) -> f64 {
        let mut ticks = [0u32; 4];
        let mut count = ticks.len() as u32;
        // SAFETY: `ticks` has room for the `count` integers asked for; the
        // host port is a send right we own and give back after the call.
        let ok = unsafe {
            let host = mach_host_self();
            let r = host_statistics(host, HOST_CPU_LOAD_INFO, ticks.as_mut_ptr(), &mut count);
            mach_port_deallocate(mach_task_self_, host);
            r == 0
        };
        if !ok {
            return 0.0;
        }
        let idle = u64::from(ticks[IDLE]);
        let total: u64 = ticks.iter().map(|&t| u64::from(t)).sum();
        let share = match machine.cpu.replace((idle, total)) {
            Some((idle0, total0)) if total > total0 => {
                1.0 - idle.saturating_sub(idle0) as f64 / (total - total0) as f64
            }
            _ => 0.0,
        };
        share.clamp(0.0, 1.0)
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    use super::{BUSY, Machine};

    pub(super) fn reason(machine: &mut Machine) -> Option<&'static str> {
        // SAFETY: all zeroes is a valid SYSTEM_POWER_STATUS.
        let mut power: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out-pointer.
        if unsafe { GetSystemPowerStatus(&mut power) } != 0 {
            if power.SystemStatusFlag == 1 {
                return Some("battery saver");
            }
            if power.ACLineStatus == 0 {
                return Some("on battery");
            }
        }
        if busy_share(machine) > BUSY {
            return Some("busy");
        }
        None
    }

    /// Share of processor time in use since the last check.
    fn busy_share(machine: &mut Machine) -> f64 {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        // SAFETY: valid out-pointers.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return 0.0;
        }
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        // Kernel time includes idle time.
        let now = (ticks(idle), ticks(kernel) + ticks(user));
        let share = match machine.cpu.replace(now) {
            Some((idle0, total0)) if now.1 > total0 => {
                let total = (now.1 - total0) as f64;
                1.0 - (now.0.saturating_sub(idle0)) as f64 / total
            }
            _ => 0.0,
        };
        share.clamp(0.0, 1.0)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::Machine;

    pub(super) fn reason(_machine: &mut Machine) -> Option<&'static str> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_then_caches() {
        let mut m = Machine::new();
        let first = m.constrained();
        assert!(m.checked.is_some());
        let when = m.checked;
        assert_eq!(m.constrained(), first);
        assert_eq!(m.checked, when);
    }
}
