//! A reservation of address space (#908, `PRD/GC_PRD.md` §11.1 and §17.3,
//! K13), re-exported at its old path: the module moved to `patina-gc` at GC
//! stage 5a.2 (#1053), where its text and tests are
//! (`patina_gc::reservation`).
//!
//! The heap's own reservation is made here ([`heap_reservation`]), with the
//! heap it serves. Its size reads the memory budget (`heap::budget`, which
//! moved to `patina-gc` with `HeapConfig` at 5a.3); the budget's test that
//! reads a real limit stays in core, since its child builds a heap.

pub use patina_gc::reservation::*;
pub use patina_gc::vm::page_size;

use crate::heap::budget::{HEAP_RESERVATION_FLOOR, MemoryLimits};
use crate::heap::config::HeapConfig;
use patina_gc::vm::default_vm;

/// The heap's reservation of address space (5a.2, #1053), made with the
/// heap: [`MemoryLimits::heap_reservation_for`] the limit `config` gives it,
/// or the floor alone where the memory commits what it reserves (an
/// allocation: under Miri, which has no budget to read either). Every heap
/// object is allocated from it; the heap's drop gives it back. Answers the
/// limits it read, too, which the heap's own limit comes from.
///
/// # Panics
///
/// Where the system refuses every size down to the floor: the heap refuses
/// to be made, with the diagnostic.
pub(crate) fn heap_reservation(config: &HeapConfig) -> (Reservation, MemoryLimits) {
    let vm = default_vm();
    let (limits, wanted) = if vm.lazy() {
        let limits = MemoryLimits::detect();
        (
            limits,
            limits.heap_reservation_for(config.heap_limit_in(&limits)),
        )
    } else {
        (MemoryLimits::default(), HEAP_RESERVATION_FLOOR)
    };
    let bytes = |size: u64| usize::try_from(size).unwrap_or(usize::MAX);
    let (wanted, floor) = (bytes(wanted), bytes(HEAP_RESERVATION_FLOOR));
    let reservation = Reservation::new_in(vm, wanted, floor).unwrap_or_else(|error| {
        panic!("patina: the heap's address-space reservation of {wanted} bytes: {error} (#1053)")
    });
    (reservation, limits)
}

// The size it asks for is a 64-bit address space's.
#[cfg(all(test, unix, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use crate::heap::budget::MemoryLimits;
    use patina_gc::vm::Mmap;

    const MIB: usize = 1 << 20;
    const GIB: usize = 1 << 30;

    /// The main stack's bounds (`heap::budget`), as a reservation's.
    const CEILING: usize = 8 * GIB;
    const FLOOR: usize = 2 * MIB;

    fn read(reservation: &Reservation, at: usize) -> u8 {
        assert!(at < reservation.size());
        // SAFETY: inside the reservation, which is readable throughout.
        unsafe { reservation.base().add(at).read() }
    }

    fn write(reservation: &mut Reservation, at: usize, byte: u8) {
        assert!(at < reservation.size());
        // SAFETY: inside the reservation, which is writable throughout and
        // held exclusively.
        unsafe { reservation.base().add(at).write(byte) }
    }

    /// How many of the first `pages` pages of the reservation are in memory.
    fn resident(reservation: &Reservation, pages: usize) -> usize {
        let mut flags = vec![0u8; pages];
        // SAFETY: the range is whole pages of the reservation, and the
        // vector has a byte for each.
        let status = unsafe {
            libc::mincore(
                reservation.base().as_ptr().cast(),
                pages * page_size(),
                flags.as_mut_ptr().cast(),
            )
        };
        assert_eq!(status, 0, "mincore: {}", std::io::Error::last_os_error());
        flags.iter().filter(|flag| *flag & 1 != 0).count()
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "Miri has no sysctlbyname on macOS, nor mincore, and backs a mapping with memory of its own"
    )]
    fn a_reservation_larger_than_memory_is_made_whole() {
        let page = page_size();
        let limits = MemoryLimits::detect();
        let physical = limits
            .physical
            .and_then(|bytes| usize::try_from(bytes).ok());
        let wanted = CEILING.max(physical.map_or(0, |bytes| bytes.saturating_mul(4))) + 1;
        let mut reservation = Reservation::new_in(Box::new(Mmap), wanted, FLOOR).unwrap();
        // Strict overcommit accounts for every mapping in full, whatever it
        // asks, and an address-space limit holds whatever is mapped.
        let accounted = std::fs::read_to_string("/proc/sys/vm/overcommit_memory")
            .is_ok_and(|mode| mode.trim() == "2");
        if limits.address_space.is_none() && !accounted {
            assert_eq!(
                reservation.size(),
                wanted.next_multiple_of(page),
                "{limits:?}"
            );
        }
        assert!(reservation.size() >= FLOOR);
        assert_eq!(reservation.size() % page, 0);
        assert_eq!(reservation.base().as_ptr().addr() % page, 0);

        // It is all there, zero, and nothing of it is in memory until it
        // is written.
        let last = reservation.size() - 1;
        assert_eq!(resident(&reservation, 16), 0);
        for at in [0, 1, page, reservation.size() / 2, last] {
            assert_eq!(read(&reservation, at), 0, "byte {at}");
            write(&mut reservation, at, 0xA5);
            assert_eq!(read(&reservation, at), 0xA5, "byte {at}");
        }
    }
}
