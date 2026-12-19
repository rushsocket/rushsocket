use serde_json::{Value, json};

/// RSS and total memory must use the same unit.
pub(crate) fn rss_percent(rss: Option<u64>, total: Option<u64>) -> Option<f64> {
    let total = total.filter(|&n| n > 0)?;
    Some(rss? as f64 / total as f64 * 100.0)
}

/// Lightweight sample for admission when full metrics are disabled.
pub fn memory_usage_percent() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let memory = std::fs::read_to_string("/proc/meminfo").ok()?;
        rss_percent(
            procfs::field(&status, "VmRSS:"),
            procfs::field(&memory, "MemTotal:"),
        )
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn system_stats() -> (Value, Value) {
    (json!({"pid": std::process::id()}), json!({}))
}

#[cfg(target_os = "linux")]
pub(crate) fn system_stats() -> (Value, Value) {
    use std::fs::read_to_string;
    let (mut process, mut system) = procfs::parse(
        &read_to_string("/proc/self/status").unwrap_or_default(),
        &read_to_string("/proc/self/stat").unwrap_or_default(),
        &read_to_string("/proc/meminfo").unwrap_or_default(),
        &read_to_string("/proc/loadavg").unwrap_or_default(),
        &read_to_string("/proc/uptime").unwrap_or_default(),
    );
    if let Ok(fds) = std::fs::read_dir("/proc/self/fd") {
        process["open_fds"] = fds.count().into();
    }
    if let Ok(cpuinfo) = read_to_string("/proc/cpuinfo") {
        system["cpu_cores"] = cpuinfo
            .lines()
            .filter(|line| line.starts_with("processor"))
            .count()
            .into();
    }
    (process, system)
}

#[cfg(any(target_os = "linux", test))]
mod procfs {
    use super::*;

    pub(super) fn field(text: &str, name: &str) -> Option<u64> {
        text.lines()
            .find_map(|line| line.strip_prefix(name))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    }

    pub(super) fn parse(
        status: &str,
        stat: &str,
        memory: &str,
        load: &str,
        uptime: &str,
    ) -> (Value, Value) {
        let mut process = json!({"pid": std::process::id()});
        for (source, key, scale) in [
            ("VmRSS:", "memory_rss_bytes", 1024),
            ("VmSize:", "memory_virtual_bytes", 1024),
            ("VmPeak:", "memory_peak_bytes", 1024),
            ("Threads:", "threads", 1),
            ("voluntary_ctxt_switches:", "voluntary_ctx_switches", 1),
            (
                "nonvoluntary_ctxt_switches:",
                "nonvoluntary_ctx_switches",
                1,
            ),
        ] {
            if let Some(n) = field(status, source).and_then(|n| n.checked_mul(scale)) {
                process[key] = n.into();
            }
        }
        // The process name may contain spaces and ')'. Fields 14/15 are
        // user/system CPU ticks, in hundredths of a second on our Linux targets.
        if let Some((_, rest)) = stat.rsplit_once(')') {
            let mut ticks = rest
                .split_whitespace()
                .skip(11)
                .map(|v| v.parse::<u64>().ok()?.checked_mul(10));
            if let (Some(Some(user)), Some(Some(system))) = (ticks.next(), ticks.next()) {
                process["cpu_user_ms"] = user.into();
                process["cpu_system_ms"] = system.into();
                process["cpu_total_ms"] = user.saturating_add(system).into();
            }
        }

        let mut system = json!({});
        for (source, key) in [
            ("MemTotal:", "memory_total_bytes"),
            ("MemAvailable:", "memory_available_bytes"),
        ] {
            if let Some(bytes) = field(memory, source).and_then(|n| n.checked_mul(1024)) {
                system[key] = bytes.into();
            }
        }
        for (key, value) in ["load_avg_1m", "load_avg_5m", "load_avg_15m"]
            .into_iter()
            .zip(load.split_whitespace())
        {
            if let Ok(n) = value.parse::<f64>() {
                system[key] = n.into();
            }
        }
        if let Some(seconds) = uptime
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<f64>().ok())
        {
            system["uptime_seconds"] = (seconds as u64).into();
        }
        (process, system)
    }

    #[test]
    fn parses_process_names_units_and_load() {
        let (p, s) = parse(
            "Threads:\t3\nVmRSS: 25 kB\nVmPeak: 50 kB\nnonvoluntary_ctxt_switches: 7",
            "42 (name ) with spaces) S 1 2 3 4 5 6 7 8 9 10 13 17 0",
            "MemTotal: 100 kB\nMemAvailable: 40 kB",
            "0.1 0.5 1.0 2/100 77",
            "123.55 30.42",
        );
        assert_eq!(p["cpu_total_ms"], 300);
        assert_eq!(p["cpu_user_ms"], 130);
        assert_eq!(p["threads"], 3);
        assert_eq!(p["nonvoluntary_ctx_switches"], 7);
        assert_eq!(p["memory_peak_bytes"], 51200);
        assert_eq!(s["memory_available_bytes"], 40960);
        assert_eq!(s["load_avg_5m"], 0.5);
        assert_eq!(s["uptime_seconds"], 123);
        assert_eq!(
            rss_percent(
                p["memory_rss_bytes"].as_u64(),
                s["memory_total_bytes"].as_u64()
            ),
            Some(25.0)
        );
    }

    #[test]
    fn malformed_or_missing_counters_are_omitted() {
        let (p, s) = parse("VmRSS: invalid", "1 (truncated)", "MemTotal: 0 kB", "", "");
        assert!(p.get("memory_rss_bytes").is_none());
        assert!(p.get("cpu_total_ms").is_none());
        assert!(s.get("uptime_seconds").is_none());
        assert_eq!(rss_percent(Some(4), Some(0)), None);
        assert_eq!(rss_percent(None, Some(100)), None);
    }
}
