//! Edge runtime primitives: device buffer ownership, RKNN adapter contract,
//! RTSP reconnect supervision and watchdog heartbeat.

pub mod device_buffer;
pub mod rknn;
pub mod rtsp;
pub mod watchdog;

pub use device_buffer::{DeviceBufferPool, DeviceLease, DevicePoolStats};
pub use rknn::{RknnBackend, RknnSession, RknnSessionStats, SimulatedRknnBackend};
pub use rtsp::{ReconnectAction, ReconnectPolicy, RtspSession, RtspState};
pub use watchdog::{Watchdog, WatchdogPolicy, WatchdogVerdict};
