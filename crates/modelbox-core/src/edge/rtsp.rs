//! Deterministic RTSP reconnect supervisor state machine.
//!
//! The state machine models disconnect detection, bounded exponential backoff
//! reconnects and give-up. It does not own sockets or decoding; an adapter
//! performs the real connect attempt and reports success/failure back.

use serde::{Deserialize, Serialize};

use crate::{FlowError, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectPolicy {
    pub max_attempts: u32,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
}

impl ReconnectPolicy {
    pub fn new(max_attempts: u32, base_backoff_ms: u64, max_backoff_ms: u64) -> Result<Self> {
        if max_attempts == 0 {
            return Err(FlowError::Execution(
                "reconnect max_attempts must be greater than zero".to_owned(),
            ));
        }
        if base_backoff_ms == 0 {
            return Err(FlowError::Execution(
                "reconnect base_backoff_ms must be greater than zero".to_owned(),
            ));
        }
        if max_backoff_ms < base_backoff_ms {
            return Err(FlowError::Execution(
                "reconnect max_backoff_ms must be >= base_backoff_ms".to_owned(),
            ));
        }
        Ok(Self {
            max_attempts,
            base_backoff_ms,
            max_backoff_ms,
        })
    }

    /// Delay before attempt `n` (1-based): base, 2*base, 4*base ... capped.
    pub fn backoff_ms(&self, attempt: u32) -> u64 {
        if attempt == 0 {
            return 0;
        }
        let shift = attempt - 1;
        if shift >= 63 {
            return self.max_backoff_ms;
        }
        self.base_backoff_ms
            .saturating_mul(1u64 << shift)
            .min(self.max_backoff_ms)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RtspState {
    Disconnected,
    Streaming,
    Reconnecting,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ReconnectAction {
    ReconnectAfterMs { attempt: u32, delay_ms: u64 },
    GiveUp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RtspStats {
    pub connects: u64,
    pub disconnects: u64,
    pub reconnect_attempts: u64,
    pub reconnect_successes: u64,
    pub failed_attempts: u64,
    pub give_ups: u64,
}

pub struct RtspSession {
    policy: ReconnectPolicy,
    state: RtspState,
    attempts: u32,
    stats: RtspStats,
}

impl RtspSession {
    pub fn new(policy: ReconnectPolicy) -> Self {
        Self {
            policy,
            state: RtspState::Disconnected,
            attempts: 0,
            stats: RtspStats::default(),
        }
    }

    pub fn policy(&self) -> ReconnectPolicy {
        self.policy
    }

    pub fn state(&self) -> RtspState {
        self.state
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    pub fn stats(&self) -> RtspStats {
        self.stats
    }

    /// Mark the initial (or post-give-up retry) connection as streaming.
    pub fn connected(&mut self) -> Result<()> {
        match self.state {
            RtspState::Disconnected | RtspState::Failed => {
                self.state = RtspState::Streaming;
                self.attempts = 0;
                self.stats.connects += 1;
                Ok(())
            }
            other => Err(FlowError::Execution(format!(
                "cannot connect from RTSP state {other:?}"
            ))),
        }
    }

    /// A streaming session was lost: begin a reconnect cycle.
    pub fn disconnect(&mut self) -> Result<ReconnectAction> {
        if self.state != RtspState::Streaming {
            return Err(FlowError::Execution(format!(
                "cannot disconnect from RTSP state {:?}",
                self.state
            )));
        }
        self.stats.disconnects += 1;
        self.state = RtspState::Reconnecting;
        self.attempts = 0;
        Ok(self.schedule_next())
    }

    /// The scheduled reconnect failed; request the next attempt or give up.
    pub fn attempt_failed(&mut self) -> Result<ReconnectAction> {
        if self.state != RtspState::Reconnecting {
            return Err(FlowError::Execution(format!(
                "cannot fail an attempt from RTSP state {:?}",
                self.state
            )));
        }
        self.stats.failed_attempts += 1;
        Ok(self.schedule_next())
    }

    /// The scheduled reconnect succeeded; resume streaming.
    pub fn attempt_succeeded(&mut self) -> Result<()> {
        if self.state != RtspState::Reconnecting {
            return Err(FlowError::Execution(format!(
                "cannot succeed an attempt from RTSP state {:?}",
                self.state
            )));
        }
        self.state = RtspState::Streaming;
        self.attempts = 0;
        self.stats.reconnect_successes += 1;
        Ok(())
    }

    fn schedule_next(&mut self) -> ReconnectAction {
        if self.attempts >= self.policy.max_attempts {
            self.state = RtspState::Failed;
            self.stats.give_ups += 1;
            return ReconnectAction::GiveUp;
        }
        self.attempts += 1;
        self.stats.reconnect_attempts += 1;
        ReconnectAction::ReconnectAfterMs {
            attempt: self.attempts,
            delay_ms: self.policy.backoff_ms(self.attempts),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> ReconnectPolicy {
        ReconnectPolicy::new(3, 100, 250).unwrap()
    }

    #[test]
    fn backoff_grows_exponentially_then_caps() {
        let p = policy();
        assert_eq!(p.backoff_ms(0), 0);
        assert_eq!(p.backoff_ms(1), 100);
        assert_eq!(p.backoff_ms(2), 200);
        assert_eq!(p.backoff_ms(3), 250);
        assert_eq!(p.backoff_ms(63), 250);
    }

    #[test]
    fn disconnect_then_successful_reconnect_restores_streaming() {
        let mut session = RtspSession::new(policy());
        session.connected().unwrap();
        assert_eq!(session.state(), RtspState::Streaming);
        assert_eq!(
            session.disconnect().unwrap(),
            ReconnectAction::ReconnectAfterMs {
                attempt: 1,
                delay_ms: 100
            }
        );
        session.attempt_succeeded().unwrap();
        assert_eq!(session.state(), RtspState::Streaming);
        assert_eq!(session.stats().disconnects, 1);
        assert_eq!(session.stats().reconnect_successes, 1);
        assert_eq!(session.stats().connects, 1);
    }

    #[test]
    fn repeated_failures_give_up_after_max_attempts() {
        let mut session = RtspSession::new(policy());
        session.connected().unwrap();
        session.disconnect().unwrap();
        assert_eq!(
            session.attempt_failed().unwrap(),
            ReconnectAction::ReconnectAfterMs {
                attempt: 2,
                delay_ms: 200
            }
        );
        assert_eq!(
            session.attempt_failed().unwrap(),
            ReconnectAction::ReconnectAfterMs {
                attempt: 3,
                delay_ms: 250
            }
        );
        assert_eq!(session.attempt_failed().unwrap(), ReconnectAction::GiveUp);
        assert_eq!(session.state(), RtspState::Failed);
        assert_eq!(session.stats().failed_attempts, 3);
        assert_eq!(session.stats().give_ups, 1);
    }

    #[test]
    fn illegal_transitions_are_rejected() {
        let mut session = RtspSession::new(policy());
        assert!(session.disconnect().is_err());
        assert!(session.attempt_failed().is_err());
        assert!(session.attempt_succeeded().is_err());
        session.connected().unwrap();
        assert!(session.connected().is_err());
        assert!(session.attempt_succeeded().is_err());
    }

    #[test]
    fn invalid_policies_fail_closed() {
        assert!(ReconnectPolicy::new(0, 100, 200).is_err());
        assert!(ReconnectPolicy::new(1, 0, 200).is_err());
        assert!(ReconnectPolicy::new(1, 200, 100).is_err());
    }
}
