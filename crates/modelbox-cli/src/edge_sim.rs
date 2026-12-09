//! `edge-sim` — deterministic edge runtime evidence without hardware.

use modelbox_core::edge::{
    DeviceBufferPool, ReconnectAction, ReconnectPolicy, RknnSession, RtspSession,
    SimulatedRknnBackend, Watchdog, WatchdogPolicy,
};
use modelbox_core::{FlowError, Result};
use serde_json::json;

pub fn run() -> Result<()> {
    let backend = SimulatedRknnBackend::new(16, 16)?;
    let mut session = RknnSession::open(backend, 2)?;
    let input = [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let output = session.infer(&input)?;
    let rknn_stats = session.stats();
    let pool_stats = session.pool_stats();
    let released = session.teardown()?;

    let mut recovery_pool = DeviceBufferPool::new(1, 64)?;
    let first = recovery_pool.acquire()?;
    let second = recovery_pool.acquire_with_recovery()?;
    let first_still_live = recovery_pool.is_live(first);
    recovery_pool.release(second)?;

    let mut rtsp = RtspSession::new(ReconnectPolicy::new(3, 100, 300)?);
    rtsp.connected()?;
    let disconnect_action = rtsp.disconnect()?;
    let retry_action = rtsp.attempt_failed()?;
    rtsp.attempt_succeeded()?;
    let rtsp_stats = rtsp.stats();

    let mut watchdog = Watchdog::new(WatchdogPolicy::new(1000, 2)?);
    watchdog.beat(0)?;
    let healthy = watchdog.check(500)?;
    let late = watchdog.check(2000)?;
    let restart = watchdog.check(2600)?;
    watchdog.restart(2700)?;
    let after_restart = watchdog.check(2800)?;
    let watchdog_stats = watchdog.stats();

    let report = json!({
        "schema": "modelbox.edge-sim.v1",
        "mode": "simulated",
        "hardware": false,
        "claim": "Deterministic host simulation of edge runtime contracts; not a real RKNN/NPU or RTSP measurement.",
        "rknn": {
            "input_bytes": 16,
            "output_bytes": output.len(),
            "output": output,
            "runs": rknn_stats.runs,
            "errors": rknn_stats.errors,
            "pool": pool_stats,
            "teardown_released": released
        },
        "device_recovery": {
            "recovered": recovery_pool.stats().recovered_allocations,
            "first_lease_still_live": first_still_live,
            "stale_releases": recovery_pool.stats().stale_releases
        },
        "rtsp": {
            "disconnect_action": disconnect_action,
            "retry_action": retry_action,
            "expected_first_retry": ReconnectAction::ReconnectAfterMs { attempt: 2, delay_ms: 200 },
            "state": rtsp.state(),
            "stats": rtsp_stats
        },
        "watchdog": {
            "healthy": healthy,
            "late": late,
            "restart": restart,
            "after_restart": after_restart,
            "stats": watchdog_stats
        }
    });

    println!("{}", serde_json::to_string_pretty(&report)?);
    if released != 0 {
        return Err(FlowError::Execution(format!(
            "rknn session teardown released {released} unexpected buffers"
        )));
    }
    Ok(())
}
