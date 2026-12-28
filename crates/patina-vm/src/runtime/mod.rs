//! VM runtime: `VmState`, the execution loop, and continuation machinery.
//!
//! `control` owns callable dispatch, resumable control transfers, and the
//! synchronous callback escape protocol. [`vm_state`] owns storage, driver
//! loops, instruction dispatch, GC safe points, and host evaluation services.
//!
//! See `docs/VM_RUNTIME.md` for the full specification.

pub(crate) mod control;
mod execution_state;
#[cfg(feature = "jit")]
pub(crate) use execution_state::{FILLS, argument_slots, fill_value};
pub mod vm_state;

pub(crate) use execution_state::Registers;

pub use vm_state::{LoadedUnit, VmState, execute};
