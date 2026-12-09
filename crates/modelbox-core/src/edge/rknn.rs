//! RKNN inference adapter contract and a deterministic simulated backend.
//!
//! The real RK3588/RKNN backend lives behind a vendor FFI feature and is
//! supplied by the board integration. This module keeps device-buffer
//! ownership explicit so the same session logic can be exercised on a host.

use serde::{Deserialize, Serialize};

use super::device_buffer::{DeviceBufferPool, DeviceLease, DevicePoolStats};
use crate::{FlowError, Result};

pub trait RknnBackend {
    fn input_bytes(&self) -> usize;

    fn output_bytes(&self) -> usize;

    fn infer(&self, input: &[u8], output: &mut [u8]) -> Result<()>;
}

/// Deterministic backend used for contract tests. It performs a fixed
/// byte transformation and never touches hardware.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SimulatedRknnBackend {
    input_bytes: usize,
    output_bytes: usize,
}

impl SimulatedRknnBackend {
    pub fn new(input_bytes: usize, output_bytes: usize) -> Result<Self> {
        if input_bytes == 0 || output_bytes == 0 {
            return Err(FlowError::Execution(
                "rknn backend buffer sizes must be greater than zero".to_owned(),
            ));
        }
        Ok(Self {
            input_bytes,
            output_bytes,
        })
    }
}

impl RknnBackend for SimulatedRknnBackend {
    fn input_bytes(&self) -> usize {
        self.input_bytes
    }

    fn output_bytes(&self) -> usize {
        self.output_bytes
    }

    fn infer(&self, input: &[u8], output: &mut [u8]) -> Result<()> {
        if input.len() != self.input_bytes {
            return Err(FlowError::Execution(format!(
                "rknn input expects {} bytes, got {}",
                self.input_bytes,
                input.len()
            )));
        }
        if output.len() != self.output_bytes {
            return Err(FlowError::Execution(format!(
                "rknn output expects {} bytes, got {}",
                self.output_bytes,
                output.len()
            )));
        }
        for (index, byte) in output.iter_mut().enumerate() {
            *byte = input[index % input.len()].wrapping_add(1);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RknnSessionStats {
    pub runs: u64,
    pub errors: u64,
}

/// Inference session that acquires a device buffer lease for every run and
/// releases it on both success and error paths.
///
/// Capture/decoder stages may pre-stage buffers with [`RknnSession::reserve_buffer`].
/// If a run finds the pool exhausted, [`RknnSession::infer`] resets the device
/// context, which invalidates those pre-staged leases; callers must re-reserve
/// after a recovery.
pub struct RknnSession<B: RknnBackend> {
    backend: B,
    pool: DeviceBufferPool,
    stats: RknnSessionStats,
}

impl<B: RknnBackend> RknnSession<B> {
    pub fn open(backend: B, pool_capacity: usize) -> Result<Self> {
        let buffer_bytes = backend.input_bytes().max(backend.output_bytes());
        let pool = DeviceBufferPool::new(pool_capacity, buffer_bytes)?;
        Ok(Self {
            backend,
            pool,
            stats: RknnSessionStats::default(),
        })
    }

    pub fn infer(&mut self, input: &[u8]) -> Result<Vec<u8>> {
        let lease = self.pool.acquire_with_recovery()?;
        let mut output = vec![0u8; self.backend.output_bytes()];
        let result = self.backend.infer(input, &mut output);
        self.pool.release(lease)?;
        match result {
            Ok(()) => {
                self.stats.runs += 1;
                Ok(output)
            }
            Err(error) => {
                self.stats.errors += 1;
                Err(error)
            }
        }
    }

    pub fn stats(&self) -> RknnSessionStats {
        self.stats
    }

    pub fn pool_stats(&self) -> DevicePoolStats {
        self.pool.stats()
    }

    /// Pre-stage a device buffer lease, e.g. for a capture/decoder stage that
    /// keeps memory reserved while the session runs. Fails when the pool has
    /// no free buffer; this path never triggers a recovery because evicting
    /// leases behind the caller's back would be unsafe outside `infer`.
    pub fn reserve_buffer(&mut self) -> Result<DeviceLease> {
        self.pool.acquire()
    }

    /// Release a lease obtained from [`RknnSession::reserve_buffer`].
    pub fn release_buffer(&mut self, lease: DeviceLease) -> Result<()> {
        self.pool.release(lease)
    }

    pub fn teardown(mut self) -> Result<usize> {
        self.pool.teardown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend() -> SimulatedRknnBackend {
        SimulatedRknnBackend::new(4, 4).unwrap()
    }

    #[test]
    fn simulated_inference_is_deterministic() {
        let mut session = RknnSession::open(backend(), 2).unwrap();
        let first = session.infer(&[1, 2, 3, 4]).unwrap();
        let second = session.infer(&[1, 2, 3, 4]).unwrap();
        assert_eq!(first, vec![2, 3, 4, 5]);
        assert_eq!(first, second);
        assert_eq!(session.stats().runs, 2);
        assert_eq!(session.pool_stats().in_use, 0);
    }

    #[test]
    fn invalid_input_releases_the_lease() {
        let mut session = RknnSession::open(backend(), 1).unwrap();
        assert!(session.infer(&[1, 2]).is_err());
        assert_eq!(session.stats().errors, 1);
        assert_eq!(session.pool_stats().in_use, 0);
    }

    #[test]
    fn exhausted_pool_recovers_before_inference() {
        // A capture stage holds the only buffer; inference cannot proceed until
        // the session resets the device context (the reachable recovery path).
        let mut session = RknnSession::open(backend(), 1).unwrap();
        let staged = session.reserve_buffer().unwrap();
        assert_eq!(session.pool_stats().in_use, 1);
        let output = session.infer(&[9, 8, 7, 6]).unwrap();
        assert_eq!(output, vec![10, 9, 8, 7]);
        assert_eq!(session.pool_stats().recoveries, 1);
        assert_eq!(session.pool_stats().recovered_allocations, 1);
        // Recovery invalidated the pre-staged lease and the run released its own.
        assert_eq!(session.pool_stats().in_use, 0);
        assert!(session.release_buffer(staged).is_ok());
        assert_eq!(session.pool_stats().stale_releases, 1);
        assert_eq!(session.stats().runs, 1);
    }

    #[test]
    fn single_run_does_not_trigger_recovery() {
        let mut session = RknnSession::open(backend(), 1).unwrap();
        let first = session.infer(&[9, 8, 7, 6]).unwrap();
        assert_eq!(first, vec![10, 9, 8, 7]);
        assert_eq!(session.pool_stats().recoveries, 0);
        assert_eq!(session.pool_stats().recovered_allocations, 0);
    }

    #[test]
    fn teardown_releases_device_buffers() {
        let session = RknnSession::open(backend(), 2).unwrap();
        assert_eq!(session.teardown().unwrap(), 0);
    }
}
