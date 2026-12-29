//! The heap's spaces (5a.5, #1053; `PRD/GC_PRD.md` §7): the carve of its
//! reservation, the block table and the block pool ([`blocks`]), and the
//! small-object space ([`sos`]) and the large-object space ([`los`], 5d.1,
//! #1056), with what the marker validates an object by (`mark`, 5a.6) and
//! the marker (`marker`, 5a.6). Core's heap has been over them since 5b.5
//! (#1054), but for the large-object space, which only this crate's tests
//! allocate in before 5d.2.

pub mod blocks;
pub mod log;
pub mod los;
pub(crate) mod mark;
pub(crate) mod marker;
pub mod sos;

pub use blocks::{BlockEntry, BlockIndex, BlockPool, Carve, Regions};
pub use log::UnloggedStore;
pub use los::{LargeCounts, LargeSwept};
pub use sos::{BumpBuffer, LocalAllocator, Spaces};
