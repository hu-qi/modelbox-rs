//! Opt-in process memory profiling (`modelbox run-memory`).
//!
//! Compiled only with the `mem-profile` feature. Wrapping the global allocator
//! adds atomic counters to every allocation, so the default build deliberately
//! keeps the uninstrumented allocator: existing `bench-*` commands must retain
//! their timing semantics.
//!
//! The measured window is `Runtime::run_plan` itself (worker/channel setup,
//! worker threads, frame processing and output capture). Graph JSON parsing,
//! plan compilation and result serialization stay outside the window so that
//! repeated runs of one graph/input produce stable allocation counts.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

use modelbox_core::{process_memory, FlowError, ProcessMemory, Runtime, Value};
use serde_json::Value as JsonValue;

use crate::read_graph;

// A few runs are needed to retire the process-scoped lazy initialization inside
// std's thread/TLS machinery; without warmup a fresh process reports a handful
// of extra transient allocations in the first window.
const DEFAULT_WARMUP: usize = 3;

const SCOPE: &str = "Runtime::run_plan: worker/channel setup, worker threads, frame processing and output capture; excludes graph JSON read/parse, plan compilation, warmup runs, CLI startup and result JSON serialization";

const NOTES: &str = "Counters are process-wide deltas of the counting global allocator and include every thread of the run, not per-node attribution. peak_live_bytes is a process-lifetime peak of live bytes, therefore an upper bound for this window. RSS values are OS observations; peak RSS is only available where the OS exposes it.";

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static DEALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static REALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);
static DEALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static PEAK_LIVE_BYTES: AtomicU64 = AtomicU64::new(0);

struct CountingAllocator;

fn add_live(size: u64) {
    let live = LIVE_BYTES.fetch_add(size, Ordering::Relaxed) + size;
    PEAK_LIVE_BYTES.fetch_max(live, Ordering::Relaxed);
}

// Saturating release without the version-dependent `fetch_update`/`try_update`
// rename: the workspace MSRV predates the renamed atomic helpers.
fn subtract_live(size: u64) {
    let mut current = LIVE_BYTES.load(Ordering::Relaxed);
    loop {
        let next = current.saturating_sub(size);
        match LIVE_BYTES.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

fn record_alloc(size: usize) {
    let size = size as u64;
    ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    ALLOCATED_BYTES.fetch_add(size, Ordering::Relaxed);
    add_live(size);
}

fn record_dealloc(size: usize) {
    let size = size as u64;
    DEALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    DEALLOCATED_BYTES.fetch_add(size, Ordering::Relaxed);
    subtract_live(size);
}

fn record_realloc(old_size: usize, new_size: usize) {
    let (old_size, new_size) = (old_size as u64, new_size as u64);
    REALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    if new_size >= old_size {
        let growth = new_size - old_size;
        ALLOCATED_BYTES.fetch_add(growth, Ordering::Relaxed);
        add_live(growth);
    } else {
        let shrink = old_size - new_size;
        DEALLOCATED_BYTES.fetch_add(shrink, Ordering::Relaxed);
        subtract_live(shrink);
    }
}

// Allocator callbacks must not allocate, lock or touch thread-local storage:
// they only update relaxed atomics, which cannot re-enter the allocator.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            record_alloc(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            record_alloc(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        record_dealloc(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_pointer = unsafe { System.realloc(pointer, layout, new_size) };
        if !new_pointer.is_null() {
            record_realloc(layout.size(), new_size);
        }
        new_pointer
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

/// Raw allocator counters at one instant of the process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AllocCounters {
    allocations: u64,
    deallocations: u64,
    reallocations: u64,
    allocated_bytes: u64,
    deallocated_bytes: u64,
    live_bytes: u64,
    peak_live_bytes: u64,
}

/// Counter changes between two samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AllocDelta {
    allocations: u64,
    deallocations: u64,
    reallocations: u64,
    allocated_bytes: u64,
    deallocated_bytes: u64,
    live_bytes_before: u64,
    live_bytes_after: u64,
    peak_live_bytes: u64,
}

impl AllocCounters {
    fn sample() -> Self {
        Self {
            allocations: ALLOCATIONS.load(Ordering::Relaxed),
            deallocations: DEALLOCATIONS.load(Ordering::Relaxed),
            reallocations: REALLOCATIONS.load(Ordering::Relaxed),
            allocated_bytes: ALLOCATED_BYTES.load(Ordering::Relaxed),
            deallocated_bytes: DEALLOCATED_BYTES.load(Ordering::Relaxed),
            live_bytes: LIVE_BYTES.load(Ordering::Relaxed),
            peak_live_bytes: PEAK_LIVE_BYTES.load(Ordering::Relaxed),
        }
    }

    fn since(self, earlier: Self) -> AllocDelta {
        AllocDelta {
            allocations: self.allocations.saturating_sub(earlier.allocations),
            deallocations: self.deallocations.saturating_sub(earlier.deallocations),
            reallocations: self.reallocations.saturating_sub(earlier.reallocations),
            allocated_bytes: self.allocated_bytes.saturating_sub(earlier.allocated_bytes),
            deallocated_bytes: self
                .deallocated_bytes
                .saturating_sub(earlier.deallocated_bytes),
            live_bytes_before: earlier.live_bytes,
            live_bytes_after: self.live_bytes,
            peak_live_bytes: self.peak_live_bytes.max(earlier.peak_live_bytes),
        }
    }
}

impl AllocDelta {
    fn live_bytes_delta(self) -> i64 {
        self.live_bytes_after as i64 - self.live_bytes_before as i64
    }
}

fn peak_rss_kb(before: &ProcessMemory, after: &ProcessMemory) -> Option<u64> {
    match (before.peak_rss_kb, after.peak_rss_kb) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn memory_json(
    delta: AllocDelta,
    rss_before: &ProcessMemory,
    rss_after: &ProcessMemory,
    warmup: usize,
    frames: usize,
) -> JsonValue {
    serde_json::json!({
        "scope": SCOPE,
        "platform": std::env::consts::OS,
        "warmup_runs": warmup,
        "frames": frames,
        "counters_are_process_wide": true,
        "allocations": delta.allocations,
        "deallocations": delta.deallocations,
        "reallocations": delta.reallocations,
        "allocated_bytes": delta.allocated_bytes,
        "deallocated_bytes": delta.deallocated_bytes,
        "live_bytes_before": delta.live_bytes_before,
        "live_bytes_after": delta.live_bytes_after,
        "live_bytes_delta": delta.live_bytes_delta(),
        "peak_live_bytes": delta.peak_live_bytes,
        "rss_kb_before": rss_before.rss_kb,
        "rss_kb_after": rss_after.rss_kb,
        "peak_rss_kb": peak_rss_kb(rss_before, rss_after),
        "rss_source": rss_after.source,
        "notes": NOTES,
    })
}

pub fn run(args: Vec<String>) -> Result<(), FlowError> {
    let usage = || FlowError::Execution(crate::usage().to_owned());
    let graph_path = args.first().cloned().ok_or_else(usage)?;
    let texts = args
        .get(1..)
        .filter(|rest| !rest.is_empty())
        .ok_or_else(usage)?;

    let graph = read_graph(&graph_path)?;
    let runtime = Runtime::default();
    let plan = runtime.compile(&graph)?;
    let warmup = DEFAULT_WARMUP;

    // Process-lifetime runtime initialization (thread/TLS lazily created singletons)
    // allocates a few transient buffers on first use. Warming the same graph up
    // outside the window keeps per-process allocation counts comparable; the
    // warmup runs are reported and excluded from the counters.
    for _ in 0..warmup {
        runtime.run_plan(&plan, texts.iter().cloned().map(Value::Text).collect())?;
    }

    // Input-frame construction stays outside the measured window, matching the
    // existing bench-* convention that excludes input preparation.
    let values: Vec<Value> = texts.iter().cloned().map(Value::Text).collect();

    let rss_before = process_memory();
    let counters_before = AllocCounters::sample();
    let result = runtime.run_plan(&plan, values)?;
    let counters_after = AllocCounters::sample();
    let rss_after = process_memory();

    let payload = serde_json::json!({
        "result": result,
        "memory": memory_json(
            counters_after.since(counters_before),
            &rss_before,
            &rss_after,
            warmup,
            texts.len(),
        ),
    });
    println!("{}", serde_json::to_string_pretty(&payload)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counters(
        allocations: u64,
        deallocations: u64,
        reallocations: u64,
        allocated_bytes: u64,
        deallocated_bytes: u64,
        live_bytes: u64,
        peak_live_bytes: u64,
    ) -> AllocCounters {
        AllocCounters {
            allocations,
            deallocations,
            reallocations,
            allocated_bytes,
            deallocated_bytes,
            live_bytes,
            peak_live_bytes,
        }
    }

    fn unavailable() -> ProcessMemory {
        ProcessMemory {
            rss_kb: None,
            peak_rss_kb: None,
            source: "test-unavailable",
        }
    }

    #[test]
    fn delta_subtracts_counters_and_keeps_live_window_bounds() {
        let before = counters(10, 8, 1, 4096, 2048, 2048, 8192);
        let after = counters(25, 20, 2, 9216, 6144, 3072, 12288);
        let delta = after.since(before);
        assert_eq!(delta.allocations, 15);
        assert_eq!(delta.deallocations, 12);
        assert_eq!(delta.reallocations, 1);
        assert_eq!(delta.allocated_bytes, 5120);
        assert_eq!(delta.deallocated_bytes, 4096);
        assert_eq!(delta.live_bytes_before, 2048);
        assert_eq!(delta.live_bytes_after, 3072);
        assert_eq!(delta.live_bytes_delta(), 1024);
        assert_eq!(delta.peak_live_bytes, 12288);
    }

    #[test]
    fn delta_saturates_when_a_counter_is_not_monotonic() {
        let delta = counters(1, 1, 0, 8, 8, 0, 64).since(counters(4, 4, 0, 64, 32, 16, 128));
        assert_eq!(delta.allocations, 0);
        assert_eq!(delta.allocated_bytes, 0);
        assert_eq!(delta.live_bytes_before, 16);
        assert_eq!(delta.live_bytes_after, 0);
        assert_eq!(delta.live_bytes_delta(), -16);
        assert_eq!(delta.peak_live_bytes, 128);
    }

    #[test]
    fn memory_json_always_exposes_the_documented_fields() {
        let delta = counters(3, 2, 1, 512, 256, 256, 1024).since(counters(0, 0, 0, 0, 0, 0, 0));
        let json = memory_json(delta, &unavailable(), &unavailable(), 0, 1);
        for field in [
            "scope",
            "platform",
            "warmup_runs",
            "frames",
            "counters_are_process_wide",
            "allocations",
            "deallocations",
            "reallocations",
            "allocated_bytes",
            "deallocated_bytes",
            "live_bytes_before",
            "live_bytes_after",
            "live_bytes_delta",
            "peak_live_bytes",
            "rss_kb_before",
            "rss_kb_after",
            "peak_rss_kb",
            "rss_source",
            "notes",
        ] {
            assert!(json.get(field).is_some(), "missing field {field}");
        }
        assert_eq!(json["allocations"], 3);
        assert_eq!(json["rss_kb_before"], JsonValue::Null);
        assert_eq!(json["peak_rss_kb"], JsonValue::Null);
        assert_eq!(json["rss_source"], "test-unavailable");
    }

    #[test]
    fn memory_json_reports_peak_live_bytes_at_least_live_bytes() {
        let delta = counters(4, 1, 0, 1024, 256, 768, 2048).since(counters(0, 0, 0, 0, 0, 0, 0));
        let json = memory_json(delta, &unavailable(), &unavailable(), 0, 1);
        assert!(
            json["peak_live_bytes"].as_u64().unwrap() >= json["live_bytes_after"].as_u64().unwrap()
        );
        assert_eq!(json["live_bytes_delta"], 768);
    }

    #[test]
    fn peak_rss_prefers_the_largest_available_sample() {
        let before = ProcessMemory {
            rss_kb: Some(1024),
            peak_rss_kb: Some(8192),
            source: "test",
        };
        let after = ProcessMemory {
            rss_kb: Some(2048),
            peak_rss_kb: Some(9216),
            source: "test",
        };
        assert_eq!(peak_rss_kb(&before, &after), Some(9216));
        assert_eq!(peak_rss_kb(&unavailable(), &before), Some(8192));
        assert_eq!(peak_rss_kb(&unavailable(), &unavailable()), None);
    }
}
