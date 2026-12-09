use modelbox_core::edge::{
    DeviceBufferPool, ReconnectAction, ReconnectPolicy, RknnSession, RtspSession, RtspState,
    SimulatedRknnBackend, Watchdog, WatchdogPolicy, WatchdogVerdict,
};

#[test]
fn simulated_rknn_session_owns_and_releases_device_buffers() {
    let backend = SimulatedRknnBackend::new(8, 8).unwrap();
    let mut session = RknnSession::open(backend, 2).unwrap();
    for _ in 0..5 {
        let output = session.infer(&[10, 20, 30, 40, 50, 60, 70, 80]).unwrap();
        assert_eq!(output, vec![11, 21, 31, 41, 51, 61, 71, 81]);
    }
    assert_eq!(session.stats().runs, 5);
    assert_eq!(session.stats().errors, 0);
    assert_eq!(session.pool_stats().in_use, 0);
    assert_eq!(session.pool_stats().acquisitions, 5);
    assert_eq!(session.pool_stats().releases, 5);
    assert_eq!(session.teardown().unwrap(), 0);
}

#[test]
fn device_context_reset_invalidates_outstanding_leases() {
    let mut pool = DeviceBufferPool::new(1, 1024).unwrap();
    let stale = pool.acquire().unwrap();
    let fresh = pool.acquire_with_recovery().unwrap();
    assert!(!pool.is_live(stale));
    assert!(pool.is_live(fresh));
    pool.release(stale).unwrap();
    assert_eq!(pool.stats().stale_releases, 1);
    pool.release(fresh).unwrap();
    assert_eq!(pool.stats().in_use, 0);
}

#[test]
fn rtsp_reconnect_cycle_is_observable() {
    let policy = ReconnectPolicy::new(2, 50, 100).unwrap();
    let mut session = RtspSession::new(policy);
    session.connected().unwrap();
    assert_eq!(
        session.disconnect().unwrap(),
        ReconnectAction::ReconnectAfterMs {
            attempt: 1,
            delay_ms: 50
        }
    );
    assert_eq!(
        session.attempt_failed().unwrap(),
        ReconnectAction::ReconnectAfterMs {
            attempt: 2,
            delay_ms: 100
        }
    );
    assert_eq!(session.attempt_failed().unwrap(), ReconnectAction::GiveUp);
    assert_eq!(session.state(), RtspState::Failed);
    assert_eq!(session.stats().failed_attempts, 2);
    assert_eq!(session.stats().give_ups, 1);
    session.connected().unwrap();
    assert_eq!(session.state(), RtspState::Streaming);
}

#[test]
fn watchdog_restart_is_reported_after_sustained_stall() {
    let policy = WatchdogPolicy::new(1000, 2).unwrap();
    let mut dog = Watchdog::new(policy);
    dog.beat(0).unwrap();
    assert_eq!(
        dog.check(1500).unwrap(),
        WatchdogVerdict::Late { misses: 1 }
    );
    assert_eq!(
        dog.check(1600).unwrap(),
        WatchdogVerdict::Restart { misses: 2 }
    );
    dog.restart(1700).unwrap();
    assert_eq!(dog.check(1800).unwrap(), WatchdogVerdict::Healthy);
    assert_eq!(dog.stats().restarts, 1);
}
