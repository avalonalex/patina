//! The heap's spaces (5a.5, #1053; `PRD/GC_PRD.md` §7): the carve of its
//! reservation, the block table and the block pool ([`blocks`]), and the
//! small-object space ([`sos`]). Nothing outside this crate's tests uses
//! them before the collector (5a.6) and the heap (#1054).

pub mod blocks;
pub mod sos;

pub use blocks::{BlockEntry, BlockIndex, BlockPool, Carve, Regions};
pub use sos::{BumpBuffer, LocalAllocator, Spaces};
