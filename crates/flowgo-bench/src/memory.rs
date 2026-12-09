//! How much memory the process has used at most, as the operating system
//! counts it.
//!
//! This is the check from outside on the memory budget's own counter: it
//! includes every mapped page of the cache and everything the budget does
//! not know about, such as the keyword indexes of open files.

/// The largest amount of physical memory the process has held, in bytes.
///
/// Linux: `VmHWM`, since the last [`reset_peak`]. Windows: the peak working
/// set since the process started. `None` on other systems.
pub fn peak() -> Option<u64> {
    imp::peak()
}

/// The physical memory the process holds now, in bytes. `None` where
/// [`peak`] is `None`.
pub fn current() -> Option<u64> {
    imp::current()
}

/// Restarts the peak from the memory held now. Returns false where the
/// system has no way to do that, which is everywhere except Linux.
pub fn reset_peak() -> bool {
    imp::reset_peak()
}

#[cfg(target_os = "linux")]
mod imp {
    fn status(field: &str) -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|line| line.starts_with(field))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kib * 1024)
    }

    pub fn peak() -> Option<u64> {
        status("VmHWM:")
    }

    pub fn current() -> Option<u64> {
        status("VmRSS:")
    }

    pub fn reset_peak() -> bool {
        std::fs::write("/proc/self/clear_refs", "5").is_ok()
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    pub fn peak() -> Option<u64> {
        counters().map(|c| c.PeakWorkingSetSize as u64)
    }

    pub fn current() -> Option<u64> {
        counters().map(|c| c.WorkingSetSize as u64)
    }

    fn counters() -> Option<PROCESS_MEMORY_COUNTERS> {
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: `PROCESS_MEMORY_COUNTERS` is a plain struct of integers, for
        // which all zeroes is a valid value. `K32GetProcessMemoryInfo` writes
        // at most `size` bytes into it, and `GetCurrentProcess` returns a
        // handle that is always valid and need not be closed.
        let counters = unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            counters.cb = size;
            if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) == 0 {
                return None;
            }
            counters
        };
        Some(counters)
    }

    pub fn reset_peak() -> bool {
        false
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    pub fn peak() -> Option<u64> {
        None
    }

    pub fn current() -> Option<u64> {
        None
    }

    pub fn reset_peak() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn the_peak_is_at_least_what_was_just_touched() {
        let block = vec![1u8; 8 << 20];
        let current = super::current().unwrap();
        let peak = super::peak().unwrap();
        assert!(current >= 8 << 20, "current {current}");
        assert!(peak >= current, "current {current}, peak {peak}");
        assert_eq!(block[block.len() - 1], 1);
    }
}
