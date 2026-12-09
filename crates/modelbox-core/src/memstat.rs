//! Best-effort OS-level process memory readings for opt-in memory profiling.
//!
//! These values are observations of the operating system, not allocator
//! accounting. Where a platform does not expose a value (for example peak RSS
//! outside Linux), the field is `None` instead of a guessed estimate.
//!
//! The readings are intended to be sampled around an execution window by the
//! caller; they carry no timestamps and do not measure latency.

/// Resident-set readings taken at one instant of the current process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessMemory {
    /// Current resident set size in KiB.
    pub rss_kb: Option<u64>,
    /// Process-lifetime peak resident set size in KiB.
    pub peak_rss_kb: Option<u64>,
    /// Where the values came from, or why they are unavailable.
    pub source: &'static str,
}

impl ProcessMemory {
    fn unavailable(source: &'static str) -> Self {
        Self {
            rss_kb: None,
            peak_rss_kb: None,
            source,
        }
    }
}

/// Sample current and peak resident set size of this process.
///
/// Linux reads `/proc/self/status` (`VmRSS`, `VmHWM`). Other Unix targets fall
/// back to `ps -o rss=` for the current value only; peak RSS is unavailable.
/// Windows and read failures report `None` with a descriptive `source`.
pub fn process_memory() -> ProcessMemory {
    platform_memory()
}

#[cfg(target_os = "linux")]
fn platform_memory() -> ProcessMemory {
    match std::fs::read_to_string("/proc/self/status") {
        Ok(contents) => {
            let (rss_kb, peak_rss_kb) = parse_status(&contents);
            ProcessMemory {
                rss_kb,
                peak_rss_kb,
                source: "procfs:/proc/self/status",
            }
        }
        Err(_) => ProcessMemory::unavailable("procfs-unreadable"),
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn platform_memory() -> ProcessMemory {
    let pid = std::process::id().to_string();
    match std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
    {
        Ok(output) if output.status.success() => ProcessMemory {
            rss_kb: parse_single_number(&String::from_utf8_lossy(&output.stdout)),
            // Peak RSS needs getrusage-style APIs that are not available without
            // an extra dependency; report the gap instead of an approximation.
            peak_rss_kb: None,
            source: "ps:-o rss",
        },
        _ => ProcessMemory::unavailable("ps-unavailable"),
    }
}

#[cfg(not(unix))]
fn platform_memory() -> ProcessMemory {
    ProcessMemory::unavailable("unavailable-on-this-platform")
}

#[cfg(any(target_os = "linux", test))]
fn parse_status(contents: &str) -> (Option<u64>, Option<u64>) {
    let mut rss_kb = None;
    let mut peak_rss_kb = None;
    for line in contents.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let parsed = value
            .split_whitespace()
            .next()
            .and_then(|raw| raw.parse().ok());
        match key {
            "VmRSS" => rss_kb = parsed,
            "VmHWM" => peak_rss_kb = parsed,
            _ => {}
        }
    }
    (rss_kb, peak_rss_kb)
}

#[cfg(all(unix, not(target_os = "linux"), not(test)))]
fn parse_single_number(contents: &str) -> Option<u64> {
    contents.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Name:\tmodelbox\nVmPeak:\t  152344 kB\nVmSize:\t  140000 kB\n\
VmHWM:\t    9216 kB\nVmRSS:\t    8192 kB\nRssAnon:\t    2048 kB\nThreads:\t6\n";

    #[test]
    fn parses_current_and_peak_resident_set() {
        assert_eq!(parse_status(STATUS), (Some(8192), Some(9216)));
    }

    #[test]
    fn missing_fields_are_reported_as_none() {
        assert_eq!(parse_status("Name:\tmodelbox\n"), (None, None));
        assert_eq!(parse_status(""), (None, None));
        assert_eq!(parse_status("VmRSS:\t    4096 kB\n"), (Some(4096), None));
    }

    #[test]
    fn unparsable_or_unrelated_lines_are_ignored() {
        let contents = "VmRSS: unavailable\nVmHWM:\nThreads: 6\n";
        assert_eq!(parse_status(contents), (None, None));
    }

    #[test]
    fn values_without_kilobyte_suffix_are_still_numeric() {
        assert_eq!(parse_status("VmRSS: 12\nVmHWM: 34\n"), (Some(12), Some(34)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_sampling_reports_procfs_values() {
        let sample = process_memory();
        assert_eq!(sample.source, "procfs:/proc/self/status");
        assert!(sample.rss_kb.is_some());
        let peak = sample.peak_rss_kb.expect("VmHWM is available on Linux");
        assert!(peak >= sample.rss_kb.unwrap());
    }

    #[test]
    fn unavailable_samples_keep_all_values_empty() {
        let sample = ProcessMemory::unavailable("test-source");
        assert_eq!(sample.rss_kb, None);
        assert_eq!(sample.peak_rss_kb, None);
        assert_eq!(sample.source, "test-source");
    }
}
