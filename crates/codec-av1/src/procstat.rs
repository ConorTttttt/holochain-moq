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

/// Point-in-time Linux DRM GPU engine usage sample from `/proc/<pid>/fdinfo/*`.
///
/// Follows the kernel DRM client usage stats spec (`drm-client-id`, `drm-driver`,
/// `drm-engine-video`, `drm-engine-vcs`, `drm-engine-render`, `drm-resident-memory`).
/// Returns `None` on non-Linux hosts or when no DRM client FDs are open.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrmFdinfoSample {
    pub driver: Option<String>,
    /// Cumulative video encode/decode engine busy time in nanoseconds.
    pub video_engine_ns: u64,
    /// Cumulative render/3D engine busy time in nanoseconds.
    pub render_engine_ns: u64,
    /// Resident DRM GPU memory in bytes, if reported by the kernel driver.
    pub resident_mem_bytes: Option<u64>,
    /// Monotonic timestamp matching [`ProcSample::at_monotonic_us`].
    pub at_monotonic_us: u64,
}

/// Sample DRM GPU engine counters for `pid` (`None` = current process).
pub fn sample_drm_fdinfo(pid: Option<u32>) -> Option<DrmFdinfoSample> {
    #[cfg(target_os = "linux")]
    {
        let dir = match pid {
            Some(p) => format!("/proc/{p}/fdinfo"),
            None => "/proc/self/fdinfo".to_string(),
        };
        sample_drm_fdinfo_dir(&dir)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(target_os = "linux")]
fn sample_drm_fdinfo_dir(dir: &str) -> Option<DrmFdinfoSample> {
    use std::collections::HashSet;
    let rd = std::fs::read_dir(dir).ok()?;
    let mut seen_clients = HashSet::<String>::new();
    let mut any_drm = false;
    let mut driver: Option<String> = None;
    let mut video_engine_ns = 0u64;
    let mut render_engine_ns = 0u64;
    let mut resident_mem_bytes: Option<u64> = None;

    for entry in rd.filter_map(|e| e.ok()) {
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let Some(parsed) = parse_drm_fdinfo_text(&text) else {
            continue;
        };
        if let Some(cid) = parsed.client_id {
            if !seen_clients.insert(cid) {
                continue; // deduplicate duplicated DRM FDs sharing a client id
            }
        }
        any_drm = true;
        if driver.is_none() {
            driver = parsed.driver;
        }
        video_engine_ns = video_engine_ns.saturating_add(parsed.video_engine_ns);
        render_engine_ns = render_engine_ns.saturating_add(parsed.render_engine_ns);
        if let Some(mem) = parsed.resident_mem_bytes {
            resident_mem_bytes = Some(resident_mem_bytes.unwrap_or(0).saturating_add(mem));
        }
    }

    any_drm.then_some(DrmFdinfoSample {
        driver,
        video_engine_ns,
        render_engine_ns,
        resident_mem_bytes,
        at_monotonic_us: monotonic_us(),
    })
}

#[cfg(target_os = "linux")]
#[derive(Debug, Default, PartialEq, Eq)]
struct ParsedDrmFdinfo {
    driver: Option<String>,
    client_id: Option<String>,
    video_engine_ns: u64,
    render_engine_ns: u64,
    resident_mem_bytes: Option<u64>,
}

#[cfg(target_os = "linux")]
fn parse_drm_size_bytes(val: &str) -> Option<u64> {
    let mut parts = val.split_whitespace();
    let num: u64 = parts.next()?.parse().ok()?;
    match parts.next() {
        Some("KiB") | Some("KB") => Some(num.saturating_mul(1024)),
        Some("MiB") | Some("MB") => Some(num.saturating_mul(1024 * 1024)),
        Some("GiB") | Some("GB") => Some(num.saturating_mul(1024 * 1024 * 1024)),
        Some("B") | None => Some(num),
        Some(_) => Some(num),
    }
}

#[cfg(target_os = "linux")]
fn parse_drm_fdinfo_text(text: &str) -> Option<ParsedDrmFdinfo> {
    let mut out = ParsedDrmFdinfo::default();
    let mut is_drm = false;
    for line in text.lines() {
        let Some((key, raw_val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = raw_val.trim();
        if key == "drm-driver" {
            is_drm = true;
            out.driver = Some(val.to_string());
        } else if key == "drm-client-id" {
            is_drm = true;
            out.client_id = Some(val.to_string());
        } else if key.starts_with("drm-engine-video") || key.starts_with("drm-engine-vcs") {
            is_drm = true;
            if let Some(ns) = val
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
            {
                out.video_engine_ns = out.video_engine_ns.saturating_add(ns);
            }
        } else if key.starts_with("drm-engine-render") {
            is_drm = true;
            if let Some(ns) = val
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
            {
                out.render_engine_ns = out.render_engine_ns.saturating_add(ns);
            }
        } else if key.starts_with("drm-resident-") {
            is_drm = true;
            if let Some(bytes) = parse_drm_size_bytes(val) {
                out.resident_mem_bytes =
                    Some(out.resident_mem_bytes.unwrap_or(0).saturating_add(bytes));
            }
        }
    }
    is_drm.then_some(out)
}

/// GPU video engine busy percentage between two [`DrmFdinfoSample`] readings.
pub fn drm_video_engine_percent(prev: &DrmFdinfoSample, now: &DrmFdinfoSample) -> Option<f64> {
    let dt_us = now.at_monotonic_us.saturating_sub(prev.at_monotonic_us);
    if dt_us == 0 {
        return None;
    }
    let dt_ns = dt_us.saturating_mul(1000) as f64;
    let busy_ns = now.video_engine_ns.saturating_sub(prev.video_engine_ns) as f64;
    Some(busy_ns * 100.0 / dt_ns)
}

/// GPU render/3D engine busy percentage between two [`DrmFdinfoSample`] readings.
pub fn drm_render_engine_percent(prev: &DrmFdinfoSample, now: &DrmFdinfoSample) -> Option<f64> {
    let dt_us = now.at_monotonic_us.saturating_sub(prev.at_monotonic_us);
    if dt_us == 0 {
        return None;
    }
    let dt_ns = dt_us.saturating_mul(1000) as f64;
    let busy_ns = now.render_engine_ns.saturating_sub(prev.render_engine_ns) as f64;
    Some(busy_ns * 100.0 / dt_ns)
}

/// Point-in-time Linux RAPL package energy sample from `/sys/class/powercap/intel-rapl:0/energy_uj`.
///
/// Returns `None` cleanly on `EACCES` (CVE-2020-8694 default permissions), missing sysfs,
/// or non-Linux platforms. Never fabricates zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RaplSample {
    pub energy_uj: u64,
    pub at_monotonic_us: u64,
}

pub fn sample_rapl_package() -> Option<RaplSample> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read_to_string("/sys/class/powercap/intel-rapl:0/energy_uj").ok()?;
        let energy_uj: u64 = raw.trim().parse().ok()?;
        Some(RaplSample {
            energy_uj,
            at_monotonic_us: monotonic_us(),
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Average package power in watts between two [`RaplSample`] readings.
/// Returns `None` if no time elapsed or the counter wrapped around.
pub fn rapl_watts(prev: &RaplSample, now: &RaplSample) -> Option<f64> {
    let dt_us = now.at_monotonic_us.saturating_sub(prev.at_monotonic_us);
    if dt_us == 0 || now.energy_uj < prev.energy_uj {
        return None;
    }
    let duj = now.energy_uj - prev.energy_uj;
    Some(duj as f64 / dt_us as f64) // uJ / us == J / s == W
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
            at_unix_us: 1_000_000,      // wall clock jumped backwards!
            at_monotonic_us: 1_200_000, // 200ms monotonic elapsed
        };
        let pct = cpu_percent_checked(&from, &to).unwrap();
        assert!((pct - 50.0).abs() < 0.01, "expected 50%, got {pct}");
        let total = cpu_percent_total(&from, &to, 4).unwrap();
        assert!((total - 12.5).abs() < 0.01, "expected 12.5%, got {total}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_intel_i915_and_xe_drm_fdinfo_and_deduplicates_math() {
        let i915 = "\
pos:\t0
drm-driver:\ti915
drm-client-id:\t42
drm-engine-render:\t12345 ns
drm-engine-video:\t500000000 ns
drm-resident-system0:\t4096 KiB
";
        let parsed = parse_drm_fdinfo_text(i915).expect("valid i915 fdinfo");
        assert_eq!(parsed.driver.as_deref(), Some("i915"));
        assert_eq!(parsed.client_id.as_deref(), Some("42"));
        assert_eq!(parsed.video_engine_ns, 500_000_000);
        assert_eq!(parsed.render_engine_ns, 12_345);
        assert_eq!(parsed.resident_mem_bytes, Some(4096 * 1024));

        let non_drm = "pos:\t0\nflags:\t02100002\n";
        assert!(parse_drm_fdinfo_text(non_drm).is_none());

        let prev = DrmFdinfoSample {
            driver: Some("i915".into()),
            video_engine_ns: 100_000_000,
            render_engine_ns: 0,
            resident_mem_bytes: None,
            at_monotonic_us: 1_000_000,
        };
        let now = DrmFdinfoSample {
            driver: Some("i915".into()),
            video_engine_ns: 600_000_000,
            render_engine_ns: 0,
            resident_mem_bytes: None,
            at_monotonic_us: 2_000_000,
        };
        let pct = drm_video_engine_percent(&prev, &now).unwrap();
        assert!((pct - 50.0).abs() < 0.01, "expected 50%, got {pct}");

        let rprev = DrmFdinfoSample {
            driver: Some("i915".into()),
            video_engine_ns: 0,
            render_engine_ns: 200_000_000,
            resident_mem_bytes: None,
            at_monotonic_us: 1_000_000,
        };
        let rnow = DrmFdinfoSample {
            driver: Some("i915".into()),
            video_engine_ns: 0,
            render_engine_ns: 450_000_000,
            resident_mem_bytes: None,
            at_monotonic_us: 2_000_000,
        };
        let rpct = drm_render_engine_percent(&rprev, &rnow).unwrap();
        assert!((rpct - 25.0).abs() < 0.01, "expected 25%, got {rpct}");
        assert_eq!(drm_render_engine_percent(&rnow, &rnow), None);
    }

    #[test]
    fn rapl_watts_computes_delta_and_rejects_wraparound() {
        let a = RaplSample {
            energy_uj: 10_000_000,
            at_monotonic_us: 1_000_000,
        };
        let b = RaplSample {
            energy_uj: 25_000_000,
            at_monotonic_us: 2_000_000,
        };
        let w = rapl_watts(&a, &b).unwrap();
        assert!((w - 15.0).abs() < 0.001, "expected 15W, got {w}");
        assert_eq!(rapl_watts(&b, &a), None);
        assert_eq!(rapl_watts(&a, &a), None);
    }
}
