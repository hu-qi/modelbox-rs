//! Deterministic device-buffer ownership model for edge backends.
//!
//! This is a host-testable contract, not a real device allocator. It models the
//! ownership and recovery rules that a vendor RKNN/`rknnrt` integration must
//! follow: every lease carries a slot generation, a device-context reset bumps
//! the pool epoch, and leases from before a reset become stale and unusable.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::{FlowError, Result};

static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

/// Opaque, copyable ownership token for one leased device buffer.
///
/// `pool_id` binds the lease to the pool that issued it, so a lease can never
/// be mistaken for one from a different pool with identical slot/epoch state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLease {
    pub pool_id: u64,
    pub slot: usize,
    pub epoch: u64,
    pub generation: u64,
    pub bytes: usize,
}

/// Point-in-time counters for observability and reproducible evidence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePoolStats {
    pub capacity: usize,
    pub buffer_bytes: usize,
    pub in_use: usize,
    pub acquisitions: u64,
    pub releases: u64,
    pub stale_releases: u64,
    pub recoveries: u64,
    pub recovered_allocations: u64,
    pub teardowns: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    used: bool,
    generation: u64,
}

/// Fixed-capacity pool of equal-sized device buffers.
///
/// `acquire_with_recovery` resets the modelled device context (freeing every
/// outstanding lease and bumping the epoch) when the pool is exhausted, then
/// retries once. Callers holding pre-reset leases observe them as stale.
pub struct DeviceBufferPool {
    pool_id: u64,
    capacity: usize,
    buffer_bytes: usize,
    slots: Vec<Slot>,
    epoch: u64,
    in_use: usize,
    closed: bool,
    stats: DevicePoolStats,
}

impl DeviceBufferPool {
    pub const MAX_CAPACITY: usize = 65_536;
    pub const MAX_BUFFER_BYTES: usize = 1 << 30;

    pub fn new(capacity: usize, buffer_bytes: usize) -> Result<Self> {
        if capacity == 0 || capacity > Self::MAX_CAPACITY {
            return Err(FlowError::Execution(format!(
                "device buffer pool capacity must be 1..={}",
                Self::MAX_CAPACITY
            )));
        }
        if buffer_bytes == 0 || buffer_bytes > Self::MAX_BUFFER_BYTES {
            return Err(FlowError::Execution(format!(
                "device buffer size must be 1..={} bytes",
                Self::MAX_BUFFER_BYTES
            )));
        }
        Ok(Self {
            pool_id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
            capacity,
            buffer_bytes,
            slots: vec![Slot::default(); capacity],
            epoch: 0,
            in_use: 0,
            closed: false,
            stats: DevicePoolStats {
                capacity,
                buffer_bytes,
                ..DevicePoolStats::default()
            },
        })
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn buffer_bytes(&self) -> usize {
        self.buffer_bytes
    }

    pub fn is_open(&self) -> bool {
        !self.closed
    }

    pub fn stats(&self) -> DevicePoolStats {
        self.stats
    }

    /// Acquire one buffer or fail when the pool is exhausted/torn down.
    pub fn acquire(&mut self) -> Result<DeviceLease> {
        self.ensure_open()?;
        self.try_acquire()
            .ok_or_else(|| FlowError::Execution("device buffer pool exhausted".to_owned()))
    }

    /// Acquire, and on exhaustion reset the device context before retrying.
    pub fn acquire_with_recovery(&mut self) -> Result<DeviceLease> {
        self.ensure_open()?;
        if let Some(lease) = self.try_acquire() {
            return Ok(lease);
        }
        self.recover()?;
        let lease = self.try_acquire().ok_or_else(|| {
            FlowError::Execution("device buffer pool exhausted after recovery".to_owned())
        })?;
        self.stats.recovered_allocations += 1;
        Ok(lease)
    }

    pub fn pool_id(&self) -> u64 {
        self.pool_id
    }

    /// Whether a lease was issued by this pool and is still valid for the
    /// current device epoch. Leases from other pools are never live here.
    pub fn is_live(&self, lease: DeviceLease) -> bool {
        !self.closed
            && lease.pool_id == self.pool_id
            && lease.epoch == self.epoch
            && lease.slot < self.capacity
            && lease.generation == self.slots[lease.slot].generation
            && self.slots[lease.slot].used
    }

    /// Release a lease.
    ///
    /// A lease from another pool is rejected with an explicit error and counted
    /// in `stale_releases`; it never touches this pool's slots. A same-pool
    /// lease invalidated by a later recovery is counted but is a no-op.
    pub fn release(&mut self, lease: DeviceLease) -> Result<()> {
        if lease.pool_id != self.pool_id {
            self.stats.stale_releases += 1;
            return Err(FlowError::Execution(
                "device lease belongs to a different buffer pool".to_owned(),
            ));
        }
        if !self.is_live(lease) {
            self.stats.stale_releases += 1;
            return Ok(());
        }
        self.slots[lease.slot].used = false;
        self.in_use -= 1;
        self.stats.in_use = self.in_use;
        self.stats.releases += 1;
        Ok(())
    }

    /// Simulate a device-context reset after an allocation failure. Every
    /// outstanding lease is invalidated and the epoch increments.
    pub fn recover(&mut self) -> Result<usize> {
        self.ensure_open()?;
        let freed = self.reset_slots()?;
        self.stats.recoveries += 1;
        Ok(freed)
    }

    /// Release everything and mark the pool closed. Idempotent.
    pub fn teardown(&mut self) -> Result<usize> {
        if self.closed {
            return Ok(0);
        }
        let freed = self.in_use;
        self.reset_slots()?;
        self.closed = true;
        self.stats.teardowns += 1;
        Ok(freed)
    }

    fn ensure_open(&self) -> Result<()> {
        if self.closed {
            return Err(FlowError::Execution(
                "device buffer pool is torn down".to_owned(),
            ));
        }
        Ok(())
    }

    fn try_acquire(&mut self) -> Option<DeviceLease> {
        let slot = self.slots.iter().position(|slot| !slot.used)?;
        let entry = &mut self.slots[slot];
        entry.used = true;
        entry.generation = entry.generation.wrapping_add(1);
        self.in_use += 1;
        self.stats.in_use = self.in_use;
        self.stats.acquisitions += 1;
        Some(DeviceLease {
            pool_id: self.pool_id,
            slot,
            epoch: self.epoch,
            generation: entry.generation,
            bytes: self.buffer_bytes,
        })
    }

    fn reset_slots(&mut self) -> Result<usize> {
        let freed = self.in_use;
        for slot in &mut self.slots {
            slot.used = false;
        }
        self.in_use = 0;
        self.stats.in_use = 0;
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| FlowError::Execution("device buffer epoch overflow".to_owned()))?;
        Ok(freed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquire_and_release_keep_accounting_balanced() {
        let mut pool = DeviceBufferPool::new(2, 4096).unwrap();
        let a = pool.acquire().unwrap();
        let b = pool.acquire().unwrap();
        assert!(pool.is_live(a));
        assert!(pool.is_live(b));
        assert_eq!(pool.stats().in_use, 2);
        pool.release(a).unwrap();
        assert!(!pool.is_live(a));
        assert_eq!(pool.stats().releases, 1);
        assert_eq!(pool.stats().in_use, 1);
        pool.release(b).unwrap();
        assert_eq!(pool.stats().in_use, 0);
    }

    #[test]
    fn exhaustion_is_recovered_by_context_reset() {
        let mut pool = DeviceBufferPool::new(1, 1024).unwrap();
        let first = pool.acquire().unwrap();
        assert!(pool.acquire().is_err());
        let second = pool.acquire_with_recovery().unwrap();
        assert_eq!(pool.stats().recoveries, 1);
        assert_eq!(pool.stats().recovered_allocations, 1);
        assert!(!pool.is_live(first));
        assert!(pool.is_live(second));
        assert_eq!(pool.stats().stale_releases, 0);
        pool.release(first).unwrap();
        assert_eq!(pool.stats().stale_releases, 1);
        assert!(pool.is_live(second));
    }

    #[test]
    fn reacquiring_a_slot_does_not_revive_an_old_lease() {
        let mut pool = DeviceBufferPool::new(1, 256).unwrap();
        let old = pool.acquire().unwrap();
        pool.release(old).unwrap();
        let new = pool.acquire().unwrap();
        assert_eq!(old.slot, new.slot);
        assert_ne!(old.generation, new.generation);
        assert!(!pool.is_live(old));
        assert!(pool.is_live(new));
    }

    #[test]
    fn teardown_is_idempotent_and_closes_pool() {
        let mut pool = DeviceBufferPool::new(2, 256).unwrap();
        let lease = pool.acquire().unwrap();
        assert_eq!(pool.teardown().unwrap(), 1);
        assert!(!pool.is_open());
        assert!(!pool.is_live(lease));
        assert_eq!(pool.teardown().unwrap(), 0);
        assert!(pool.acquire().is_err());
        assert!(pool.recover().is_err());
        assert_eq!(pool.stats().teardowns, 1);
    }

    #[test]
    fn lease_from_another_pool_is_rejected_without_touching_slots() {
        let mut pool_a = DeviceBufferPool::new(1, 128).unwrap();
        let mut pool_b = DeviceBufferPool::new(1, 128).unwrap();
        let lease_a = pool_a.acquire().unwrap();
        let lease_b = pool_b.acquire().unwrap();
        assert_ne!(lease_a.pool_id, lease_b.pool_id);
        assert_eq!(lease_a.slot, lease_b.slot);
        assert_eq!(lease_a.epoch, lease_b.epoch);
        assert_eq!(lease_a.generation, lease_b.generation);
        assert!(!pool_b.is_live(lease_a));

        assert!(pool_b.release(lease_a).is_err());
        assert_eq!(pool_b.stats().stale_releases, 1);
        assert_eq!(pool_b.stats().releases, 0);
        assert!(pool_b.is_live(lease_b));
        assert_eq!(pool_b.stats().in_use, 1);
        assert!(pool_b.acquire().is_err());

        pool_b.release(lease_b).unwrap();
        let next = pool_b.acquire().unwrap();
        assert_eq!(next.slot, lease_b.slot);
        assert_eq!(next.generation, lease_b.generation + 1);
        pool_a.release(lease_a).unwrap();
        assert_eq!(pool_a.stats().releases, 1);
    }

    #[test]
    fn invalid_configuration_fails_closed() {
        assert!(DeviceBufferPool::new(0, 64).is_err());
        assert!(DeviceBufferPool::new(1, 0).is_err());
        assert!(DeviceBufferPool::new(DeviceBufferPool::MAX_CAPACITY + 1, 64).is_err());
        assert!(DeviceBufferPool::new(1, DeviceBufferPool::MAX_BUFFER_BYTES + 1).is_err());
    }
}
