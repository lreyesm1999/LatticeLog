//! CPU time and resident memory of this process, read from the operating system without a dependency: `/proc/self`
//! on Linux, `GetProcessTimes` and `K32GetProcessMemoryInfo` on Windows. Elsewhere both are unknown (`None`), and the
//! console says they are not measured there.

/// What the operating system reports for this process now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    /// User plus system CPU time since the process started, in seconds.
    pub cpu_seconds: Option<f64>,
    /// Resident memory (the working set on Windows), in bytes.
    pub memory_bytes: Option<u64>,
}

/// Logical CPUs available to this process; a CPU percentage of 100 is one of them.
pub fn cores() -> Option<usize> {
    std::thread::available_parallelism().ok().map(usize::from)
}

#[cfg(target_os = "linux")]
pub fn usage() -> Usage {
    // Fields 14 and 15 of /proc/self/stat, in clock ticks; the kernel reports them in USER_HZ, which is 100 on every
    // Linux architecture this builds for. The command name (field 2) may hold spaces, so fields count after its ")".
    let cpu_seconds = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|stat| {
            let rest = &stat[stat.rfind(')')? + 1..];
            let fields: Vec<&str> = rest.split_whitespace().collect();
            let user: u64 = fields.get(11)?.parse().ok()?;
            let system: u64 = fields.get(12)?.parse().ok()?;
            Some((user + system) as f64 / 100.0)
        });
    let memory_bytes = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
            let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
            Some(kib * 1024)
        });
    Usage {
        cpu_seconds,
        memory_bytes,
    }
}

#[cfg(windows)]
pub fn usage() -> Usage {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct MemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut MemoryCounters,
            size: u32,
        ) -> i32;
    }

    let ticks = |time: &FileTime| (u64::from(time.high) << 32 | u64::from(time.low)) as f64 / 1e7;
    let (mut creation, mut exit, mut kernel, mut user) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    let mut counters = MemoryCounters {
        cb: std::mem::size_of::<MemoryCounters>() as u32,
        ..MemoryCounters::default()
    };
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing; both calls only write into the
    // structures passed, which live on this stack frame and have the layout and size the API expects.
    let (times, memory) = unsafe {
        let process = GetCurrentProcess();
        (
            GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user),
            K32GetProcessMemoryInfo(process, &mut counters, counters.cb),
        )
    };
    Usage {
        cpu_seconds: (times != 0).then(|| ticks(&kernel) + ticks(&user)),
        memory_bytes: (memory != 0).then_some(counters.working_set_size as u64),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn usage() -> Usage {
    Usage::default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_process_reports_cpu_and_memory_where_measured() {
        let usage = super::usage();
        if cfg!(any(target_os = "linux", windows)) {
            assert!(
                usage.memory_bytes.is_some_and(|bytes| bytes > 0),
                "{usage:?}"
            );
            assert!(
                usage.cpu_seconds.is_some_and(|seconds| seconds >= 0.0),
                "{usage:?}"
            );
        }
        assert!(super::cores().is_some_and(|cores| cores > 0));
    }
}
