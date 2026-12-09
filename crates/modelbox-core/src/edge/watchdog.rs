//! Deterministic heartbeat watchdog for long-running edge processes.
//!
//! The supervisor supplies monotonic millisecond timestamps, so the verdict is
//! independent of wall-clock time and safe to assert in tests. A `Restart`
//! verdict is advisory: an external process supervisor performs the restart.

use serde::{Deserialize, Serialize};

use crate::{FlowError, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogPolicy {
    /// Maximum allowed gap between heartbeats, in milliseconds.
    pub timeout_ms: u64,
    /// Consecutive late checks required before recommending a restart.
    pub max_misses: u32,
}

impl WatchdogPolicy {
    pub fn new(timeout_ms: u64, max_misses: u32) -> Result<Self> {
        if timeout_ms == 0 {
            return Err(FlowError::Execution(
                "watchdog timeout_ms must be greater than zero".to_owned(),
            ));
        }
        if max_misses == 0 {
            return Err(FlowError::Execution(
                "watchdog max_misses must be greater than zero".to_owned(),
            ));
        }
        Ok(Self {
            timeout_ms,
            max_misses,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WatchdogVerdict {
    Healthy,
    Late { misses: u32 },
    Restart { misses: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogStats {
    pub beats: u64,
    pub checks: u64,
    pub late_checks: u64,
    pub restarts: u64,
}

pub struct Watchdog {
    policy: WatchdogPolicy,
    last_beat_ms: Option<u64>,
    misses: u32,
    stats: WatchdogStats,
}

impl Watchdog {
    pub fn new(policy: WatchdogPolicy) -> Self {
        Self {
            policy,
            last_beat_ms: None,
            misses: 0,
            stats: WatchdogStats::default(),
        }
    }

    pub fn policy(&self) -> WatchdogPolicy {
        self.policy
    }

    pub fn stats(&self) -> WatchdogStats {
        self.stats
    }

    pub fn misses(&self) -> u32 {
        self.misses
    }

    /// Record a heartbeat. Timestamps must be non-decreasing.
    pub fn beat(&mut self, now_ms: u64) -> Result<()> {
        if let Some(last) = self.last_beat_ms {
            if now_ms < last {
                return Err(FlowError::Execution(
                    "watchdog heartbeat timestamp moved backwards".to_owned(),
                ));
            }
        }
        self.last_beat_ms = Some(now_ms);
        self.misses = 0;
        self.stats.beats += 1;
        Ok(())
    }

    /// Evaluate liveness at `now_ms`. Without any heartbeat the watchdog is
    /// considered not yet started and reports `Healthy`.
    pub fn check(&mut self, now_ms: u64) -> Result<WatchdogVerdict> {
        self.stats.checks += 1;
        let last = match self.last_beat_ms {
            Some(last) => last,
            None => return Ok(WatchdogVerdict::Healthy),
        };
        if now_ms < last {
            return Err(FlowError::Execution(
                "watchdog check timestamp moved backwards".to_owned(),
            ));
        }
        let elapsed = now_ms - last;
        if elapsed <= self.policy.timeout_ms {
            self.misses = 0;
            return Ok(WatchdogVerdict::Healthy);
        }
        self.misses = self.misses.saturating_add(1);
        self.stats.late_checks += 1;
        if self.misses >= self.policy.max_misses {
            Ok(WatchdogVerdict::Restart {
                misses: self.misses,
            })
        } else {
            Ok(WatchdogVerdict::Late {
                misses: self.misses,
            })
        }
    }

    /// Acknowledge an external restart and resume supervision at `now_ms`.
    /// Timestamps must not move backwards relative to the last heartbeat or
    /// restart, so a late-arriving restart cannot mask a later stall.
    pub fn restart(&mut self, now_ms: u64) -> Result<()> {
        if let Some(last) = self.last_beat_ms {
            if now_ms < last {
                return Err(FlowError::Execution(
                    "watchdog restart timestamp moved backwards".to_owned(),
                ));
            }
        }
        self.last_beat_ms = Some(now_ms);
        self.misses = 0;
        self.stats.restarts += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watchdog() -> Watchdog {
        Watchdog::new(WatchdogPolicy::new(1000, 3).unwrap())
    }

    #[test]
    fn timely_heartbeats_stay_healthy() {
        let mut dog = watchdog();
        dog.beat(0).unwrap();
        assert_eq!(dog.check(500).unwrap(), WatchdogVerdict::Healthy);
        dog.beat(900).unwrap();
        assert_eq!(dog.check(1800).unwrap(), WatchdogVerdict::Healthy);
        assert_eq!(dog.stats().beats, 2);
    }

    #[test]
    fn late_checks_accumulate_until_restart_is_requested() {
        let mut dog = watchdog();
        dog.beat(0).unwrap();
        assert_eq!(
            dog.check(1001).unwrap(),
            WatchdogVerdict::Late { misses: 1 }
        );
        assert_eq!(
            dog.check(1500).unwrap(),
            WatchdogVerdict::Late { misses: 2 }
        );
        assert_eq!(
            dog.check(2000).unwrap(),
            WatchdogVerdict::Restart { misses: 3 }
        );
        assert_eq!(dog.stats().late_checks, 3);
    }

    #[test]
    fn a_fresh_beat_clears_lateness() {
        let mut dog = watchdog();
        dog.beat(0).unwrap();
        assert_eq!(
            dog.check(2000).unwrap(),
            WatchdogVerdict::Late { misses: 1 }
        );
        dog.beat(2100).unwrap();
        assert_eq!(dog.check(2200).unwrap(), WatchdogVerdict::Healthy);
        assert_eq!(dog.misses(), 0);
    }

    #[test]
    fn restart_resets_supervision() {
        let mut dog = watchdog();
        dog.beat(0).unwrap();
        let _ = dog.check(5000).unwrap();
        dog.restart(6000).unwrap();
        assert_eq!(dog.check(6500).unwrap(), WatchdogVerdict::Healthy);
        assert_eq!(dog.stats().restarts, 1);
    }

    #[test]
    fn restart_rejects_backwards_timestamp() {
        let mut dog = watchdog();
        dog.beat(5000).unwrap();
        assert!(dog.restart(1000).is_err());
        assert_eq!(dog.stats().restarts, 0);
        // The rejected restart changed nothing: the stall is still detected.
        assert_eq!(
            dog.check(6999).unwrap(),
            WatchdogVerdict::Late { misses: 1 }
        );
        dog.restart(7000).unwrap();
        assert_eq!(dog.check(7500).unwrap(), WatchdogVerdict::Healthy);
    }

    #[test]
    fn unstarted_and_invalid_inputs_are_handled() {
        let mut dog = watchdog();
        assert_eq!(dog.check(10).unwrap(), WatchdogVerdict::Healthy);
        dog.beat(100).unwrap();
        assert!(dog.beat(99).is_err());
        assert!(dog.check(99).is_err());
        assert!(WatchdogPolicy::new(0, 1).is_err());
        assert!(WatchdogPolicy::new(1, 0).is_err());
    }
}
