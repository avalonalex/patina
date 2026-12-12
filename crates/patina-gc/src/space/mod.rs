//! The heap's spaces (5a.5, #1053; `PRD/GC_PRD.md` §7): the carve of its
//! reservation, the block table and the block pool ([`blocks`]), and the
//! small-object space ([`sos`]), with what the marker validates an object
//! by (`mark`, 5a.6) and the marker (`marker`, 5a.6). Nothing outside this crate's tests uses them before
//! the collector's switch (5a.12c) and the heap (#1054).

pub mod blocks;
pub(crate) mod mark;
pub(crate) mod marker;
pub mod sos;

pub use blocks::{BlockEntry, BlockIndex, BlockPool, Carve, Regions};
pub use sos::{BumpBuffer, LocalAllocator, Spaces};
