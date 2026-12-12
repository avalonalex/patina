//! Pins (`PRD/GC_PRD.md` §11.3, §14; D17 on #1053): an object kept at its
//! address while a token lives, for a C call that holds its address.
//! Nothing pins before stage 8.
//!
//! Neither type is unsafe, and neither has a `# Safety`. The table only
//! counts. That an object stays put while a token lives is the collector's
//! promise ([`Collector`](crate::Collector)'s ninth clause). That the
//! address is used only while the token lives, and that the object stays
//! reachable meanwhile, are the caller's, by
//! [`Collector::pin`](crate::Collector::pin)'s contract: a pin keeps an
//! object in place, not alive. A token made from a table other than its
//! collector's pins nothing that collector reads.

use std::fmt;
use std::rc::{Rc, Weak};

use crate::table::HeapTable;
use crate::word::Address;

/// A collector's pin counts by address, each until its last token drops.
/// Behind [`HeapTable`] (#687): a token's drop changes it, and nothing a
/// table entry holds runs code. `Rc` now, `Arc` under `threaded` at stage 9.
pub struct PinTable {
    pins: HeapTable<Vec<(Address, u32)>>,
}

impl PinTable {
    /// A table with nothing pinned, held as its tokens hold it.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            pins: HeapTable::new(Vec::new()),
        })
    }

    /// Pin `obj` until the token drops: the count of its pins goes up by
    /// one.
    ///
    /// # Panics
    ///
    /// If one address is pinned `u32::MAX` times at once.
    pub fn pin(self: &Rc<Self>, obj: Address) -> PinToken {
        self.pins
            .with_mut(|pins| match pins.iter_mut().find(|(at, _)| *at == obj) {
                Some((_, count)) => {
                    *count = count.checked_add(1).expect("an address pinned 2^32 times");
                }
                None => pins.push((obj, 1)),
            });
        PinToken {
            table: Rc::downgrade(self),
            obj,
        }
    }

    /// Whether a token on `obj` is alive: what a collector that moves asks
    /// before it moves an object.
    pub fn is_pinned(&self, obj: Address) -> bool {
        self.pins.with(|pins| pins.iter().any(|(at, _)| *at == obj))
    }

    fn unpin(&self, obj: Address) {
        self.pins.with_mut(|pins| {
            let entry = pins.iter().position(|(at, _)| *at == obj);
            debug_assert!(entry.is_some(), "an unpin of an address not pinned");
            if let Some(entry) = entry {
                if pins[entry].1 == 1 {
                    pins.swap_remove(entry);
                } else {
                    pins[entry].1 -= 1;
                }
            }
        });
    }
}

impl fmt::Debug for PinTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pinned = self.pins.with(Vec::len);
        write!(f, "PinTable({pinned} pinned)")
    }
}

/// A pin, held across a C call (`PRD/GC_PRD.md` §11.3). It holds its table
/// weakly, so a drop after the heap's teardown is a no-op. Not `Clone`,
/// since each token is one pin.
#[must_use = "the object stays pinned only while its token lives"]
pub struct PinToken {
    table: Weak<PinTable>,
    obj: Address,
}

impl PinToken {
    /// A token that pins nothing, from a collector that never moves an
    /// object (`GcAttrs::can_pin` and `can_move` both false).
    pub const fn inert(obj: Address) -> Self {
        Self {
            table: Weak::new(),
            obj,
        }
    }

    /// The pinned object's address.
    pub fn address(&self) -> Address {
        self.obj
    }
}

impl Drop for PinToken {
    fn drop(&mut self) {
        if let Some(table) = self.table.upgrade() {
            table.unpin(self.obj);
        }
    }
}

impl fmt::Debug for PinToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PinToken({:#x})", self.obj.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two tokens on one address pin it until the second drops.
    #[test]
    fn two_tokens_on_one_address_pin_it_until_both_drop() {
        let table = PinTable::new();
        let at = Address::new(0x1000);
        let first = table.pin(at);
        let second = table.pin(at);
        assert!(table.is_pinned(at));
        assert_eq!(format!("{table:?}"), "PinTable(1 pinned)");
        assert_eq!(format!("{first:?}"), "PinToken(0x1000)");
        drop(first);
        assert!(table.is_pinned(at), "the second token still pins it");
        drop(second);
        assert!(!table.is_pinned(at));
        assert_eq!(format!("{table:?}"), "PinTable(0 pinned)");
    }

    /// A token's drop unpins its own address alone, wherever its entry is.
    #[test]
    fn tokens_on_two_addresses_unpin_only_their_own() {
        let table = PinTable::new();
        let (a, b, c) = (Address::new(0x10), Address::new(0x20), Address::new(0x30));
        let (_a, token_b, _c) = (table.pin(a), table.pin(b), table.pin(c));
        assert_eq!(token_b.address(), b);
        drop(token_b);
        assert!(table.is_pinned(a));
        assert!(!table.is_pinned(b));
        assert!(table.is_pinned(c));
    }

    /// A token kept past its table drops harmlessly, and holds the table
    /// weakly: the table is gone while the token lives.
    #[test]
    fn a_token_dropped_after_its_table_drops_harmlessly() {
        let table = PinTable::new();
        let token = table.pin(Address::new(0x40));
        let weak = Rc::downgrade(&table);
        drop(table);
        assert!(weak.upgrade().is_none(), "the token keeps no table alive");
        assert_eq!(token.address(), Address::new(0x40));
        drop(token);
    }

    /// An inert token pins nothing, and needs no table to drop.
    #[test]
    fn an_inert_token_pins_nothing() {
        let at = Address::new(0x50);
        let token = PinToken::inert(at);
        assert_eq!(token.address(), at);
        let table = PinTable::new();
        assert!(!table.is_pinned(at));
        drop(token);
        assert!(!table.is_pinned(at));
    }
}
