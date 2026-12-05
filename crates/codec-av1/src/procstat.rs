//! Cross-platform process CPU, memory, thread, and uptime sampling.
//!
//! * **Linux:** reads `/proc/self/stat` and `/proc/self/status` (and `/proc/<pid>/{stat,status}`
//!   for external capture subprocesses such as `gst-launch-1.0`).
//! * **Windows:** calls Win32 `kernel32.dll` (`GetCurrentProcess`, `GetProcessTimes`,
//!   `K32GetProcessMemoryInfo`, `CreateToolhelp32Snapshot` / `Thread32First` / `Thread32Next`)
//!   with zero additional crate dependencies.
//! * **Other platforms:** returns `None` (explicitly unavailable, never fabricated as zero).
//!
//! Interval CPU percentages use a monotonic clock (`Instant`), never wall-clock `SystemTime`,
//! so NTP adjustments cannot distort utilisation measurements.

use crate::unix_us;
use std::sync::OnceLock;
use std::time::Instant;

/// Monotonic origin for this process (initialized on first query or startup).
static PROCESS_ORIGIN: OnceLock<Instant> = OnceLock::new();

fn process_origin() -> Instant {
    *PROCESS_ORIGIN.get_or_init(Instant::now)
}

/// Monotonic microseconds since process origin.
fn monotonic_us() -> u64 {
    process_origin().elapsed().as_micros() as u64
}

/// Seconds elapsed since the process monitoring origin (monotonic).
pub fn uptime_seconds() -> f64 {
    process_origin().elapsed().as_secs_f64()
}

/// One point-in-time process resource reading. CPU time is cumulative across all threads;
/// take two readings and use [`cpu_percent`] / [`cpu_percent_checked`] / [`cpu_percent_total`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcSample {
    /// User + system/kernel CPU time of all threads of this process, microseconds.
    pub cpu_us: u64,
    /// Resident memory (Linux VmRSS) or Working Set size (Windows WorkingSetSize), bytes.
    pub rss_bytes: u64,
    pub threads: u32,
    /// Wall clock of the reading ([`unix_us`]), retained for cross-log alignment.
    pub at_unix_us: u64,
    /// Monotonic clock of the reading (microseconds since process origin), used for CPU% deltas.
    pub at_monotonic_us: u64,
}

/// Read this process's usage now (`None` on unsupported OSes or if OS counters are unreadable).
pub fn sample() -> Option<ProcSample> {
    #[cfg(target_os = "linux")]
    {
        sample_linux_proc("/proc/self")
    }
    #[cfg(windows)]
    {
        windows_impl::sample_current()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

/// Read an external process's usage by OS PID (e.g. Linux `gst-launch-1.0` capture subprocess).
/// Returns `None` if the process has exited, is unreadable, or on platforms where PID sampling
/// is not implemented.
pub fn sample_pid(pid: u32) -> Option<ProcSample> {
    #[cfg(target_os = "linux")]
    {
        sample_linux_proc(&format!("/proc/{pid}"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(target_os = "linux")]
fn sample_linux_proc(base: &str) -> Option<ProcSample> {
    /// Kernel clock ticks per second (`_SC_CLK_TCK`), 100 on every mainstream Linux.
    const CLK_TCK: u64 = 100;
    let stat = std::fs::read_to_string(format!("{base}/stat")).ok()?;
    // Fields after the parenthesised command name (which may itself contain spaces/parens).
    let rest = stat.rsplit_once(')')?.1.trim_start();
    let f: Vec<&str> = rest.split_whitespace().collect();
    // state ppid pgrp session tty_nr tpgid flags minflt cminflt majflt cmajflt utime stime ...
    // num_threads
    let utime: u64 = f.get(11)?.parse().ok()?;
    let stime: u64 = f.get(12)?.parse().ok()?;
    let threads: u32 = f.get(17)?.parse().ok()?;
    let status = std::fs::read_to_string(format!("{base}/status")).ok()?;
    let rss_kb: u64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(ProcSample {
        cpu_us: (utime + stime) * 1_000_000 / CLK_TCK,
        rss_bytes: rss_kb * 1024,
        threads,
        at_unix_us: unix_us(),
        at_monotonic_us: monotonic_us(),
    })
}

#[cfg(windows)]
mod windows_impl {
    use super::{monotonic_us, unix_us, ProcSample};
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;
    type SizeT = usize;

    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const TH32CS_SNAPTHREAD: Dword = 0x0000_0004;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime {
        low: Dword,
        high: Dword,
    }

    impl FileTime {
        fn to_micros(self) -> u64 {
            let ticks_100ns = ((self.high as u64) << 32) | (self.low as u64);
            ticks_100ns / 10
        }
    }

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: Dword,
        page_fault_count: Dword,
        peak_working_set_size: SizeT,
        working_set_size: SizeT,
        quota_peak_paged_pool_usage: SizeT,
        quota_paged_pool_usage: SizeT,
        quota_peak_non_paged_pool_usage: SizeT,
        quota_non_paged_pool_usage: SizeT,
        pagefile_usage: SizeT,
        peak_pagefile_usage: SizeT,
    }

    #[repr(C)]
    struct ThreadEntry32 {
        dw_size: Dword,
        cnt_usage: Dword,
        th32_thread_id: Dword,
        th32_owner_process_id: Dword,
        tp_base_pri: i32,
        tp_delta_pri: i32,
        dw_flags: Dword,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn GetCurrentProcessId() -> Dword;
        fn GetProcessTimes(
            h_process: Handle,
            creation_time: *mut FileTime,
            exit_time: *mut FileTime,
            kernel_time: *mut FileTime,
            user_time: *mut FileTime,
        ) -> Bool;
        fn K32GetProcessMemoryInfo(
            h_process: Handle,
            ppsmem_counters: *mut ProcessMemoryCounters,
            cb: Dword,
        ) -> Bool;
        fn CreateToolhelp32Snapshot(dw_flags: Dword, th32_process_id: Dword) -> Handle;
        fn Thread32First(h_snapshot: Handle, lpte: *mut ThreadEntry32) -> Bool;
        fn Thread32Next(h_snapshot: Handle, lpte: *mut ThreadEntry32) -> Bool;
        fn CloseHandle(h_object: Handle) -> Bool;
    }

    fn count_current_process_threads(pid: Dword) -> Option<u32> {
        // SAFETY: Win32 toolhelp snapshot API; handle is always closed before returning.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut entry: ThreadEntry32 = zeroed();
            entry.dw_size = size_of::<ThreadEntry32>() as Dword;
            let mut count = 0u32;
            if Thread32First(snap, &mut entry) != 0 {
                loop {
                    if entry.th32_owner_process_id == pid {
                        count = count.saturating_add(1);
                    }
                    if Thread32Next(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            Some(count.max(1))
        }
    }

    pub fn sample_current() -> Option<ProcSample> {
        // SAFETY: All pointers reference valid stack-allocated structs with initialized sizes.
        unsafe {
            let proc_handle = GetCurrentProcess();
            let pid = GetCurrentProcessId();
            let mut creation: FileTime = zeroed();
            let mut exit: FileTime = zeroed();
            let mut kernel: FileTime = zeroed();
            let mut user: FileTime = zeroed();
            if GetProcessTimes(
                proc_handle,
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            ) == 0
            {
                return None;
            }
            let mut pmc: ProcessMemoryCounters = zeroed();
            pmc.cb = size_of::<ProcessMemoryCounters>() as Dword;
            if K32GetProcessMemoryInfo(proc_handle, &mut pmc, pmc.cb) == 0 {
                return None;
            }
            let threads = count_current_process_threads(pid).unwrap_or(1);
            Some(ProcSample {
                cpu_us: kernel.to_micros().saturating_add(user.to_micros()),
                rss_bytes: pmc.working_set_size as u64,
                threads,
                at_unix_us: unix_us(),
                at_monotonic_us: monotonic_us(),
            })
        }
    }
}

fn elapsed_us(from: &ProcSample, to: &ProcSample) -> u64 {
    if to.at_monotonic_us > 0 && from.at_monotonic_us > 0 {
        to.at_monotonic_us.saturating_sub(from.at_monotonic_us)
    } else {
        to.at_unix_us.saturating_sub(from.at_unix_us)
    }
}

/// CPU used between two readings as a percentage of **one logical core**: `100.0` = one core
/// fully busy, `400.0` = four cores busy. Returns `None` if no monotonic time elapsed.
pub fn cpu_percent_checked(from: &ProcSample, to: &ProcSample) -> Option<f64> {
    let wall = elapsed_us(from, to);
    if wall == 0 {
        return None;
    }
    Some(to.cpu_us.saturating_sub(from.cpu_us) as f64 * 100.0 / wall as f64)
}

/// CPU used between two readings as a percentage of ONE core (backward-compatible `f64`,
/// returning `0.0` when `elapsed == 0`). Prefer [`cpu_percent_checked`] when distinguishing
/// unavailable from zero.
pub fn cpu_percent(from: &ProcSample, to: &ProcSample) -> f64 {
    cpu_percent_checked(from, to).unwrap_or(0.0)
}

/// CPU used between two readings normalized to total host logical CPU capacity (`0.0..=100.0`).
/// Returns `None` if no time elapsed or `cores == 0`.
pub fn cpu_percent_total(from: &ProcSample, to: &ProcSample, cores: usize) -> Option<f64> {
    if cores == 0 {
        return None;
    }
    cpu_percent_checked(from, to).map(|single_core| (single_core / cores as f64).min(100.0))
}

/// Logical CPUs available to this process.
pub fn cpu_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_is_plausible_and_busy_work_shows_as_cpu() {
        let a = sample().expect("process stats readable on Linux/Windows");
        assert!(a.rss_bytes > 1_000_000 && a.threads >= 1, "{a:?}");
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed() < std::time::Duration::from_millis(300) {
            x = x.wrapping_add(std::hint::black_box(1));
        }
        assert!(x > 0);
        let b = sample().unwrap();
        let pct = cpu_percent(&a, &b);
        assert!(
            pct > 40.0 && pct < 400.0 * cpu_count() as f64,
            "busy loop read as {pct}%"
        );
        assert_eq!(cpu_percent(&a, &a), 0.0);
        assert_eq!(cpu_percent_checked(&a, &a), None);
        let total = cpu_percent_total(&a, &b, cpu_count()).unwrap();
        assert!(total > 0.0 && total <= 100.0, "total={total}");
        assert!(uptime_seconds() >= 0.0);
        assert!(cpu_count() >= 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sample_pid_reads_current_process_and_returns_none_for_invalid_pid() {
        let pid = std::process::id();
        let s = sample_pid(pid).expect("current pid readable via /proc/<pid>");
        assert!(s.rss_bytes > 1_000_000 && s.threads >= 1);
        assert_eq!(sample_pid(u32::MAX), None);
    }

    #[test]
    fn monotonic_delta_ignores_wall_clock_jumps() {
        let from = ProcSample {
            cpu_us: 100_000,
            rss_bytes: 10_000_000,
            threads: 4,
            at_unix_us: 2_000_000,
            at_monotonic_us: 1_000_000,
        };
        let to = ProcSample {
            cpu_us: 200_000,
            rss_bytes: 10_000_000,
            threads: 4,
            at_unix_us: 1_000_000, // wall clock jumped backwards!
            at_monotonic_us: 1_200_000, // 200ms monotonic elapsed
        };
        let pct = cpu_percent_checked(&from, &to).unwrap();
        assert!((pct - 50.0).abs() < 0.01, "expected 50%, got {pct}");
        let total = cpu_percent_total(&from, &to, 4).unwrap();
        assert!((total - 12.5).abs() < 0.01, "expected 12.5%, got {total}");
    }
}
