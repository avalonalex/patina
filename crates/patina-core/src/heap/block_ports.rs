//! Ports in the collector's blocks (`PRD/GC_PRD.md` §6; GC stage 5c.10,
//! #1055).
//!
//! **The object** is 16 B, headered under `1111` as the kinds of
//! `heap/block_objects.rs` are: its header, and the number of the entry of
//! the heap's `PortTable` that holds the port itself (#785), a fixnum. No
//! walk follows the number, and the table judges a dead object's entry by
//! the object's mark: the sweep's pass a plain port's, the `FinalRegistry` a
//! file's (`heap/finalize.rs`). Nothing writes the object after it is made.
//!
//! It goes to the apart lane (5c.4): most ports are string ports, read or
//! written once and dropped.

use std::rc::Rc;

use super::block_objects::{Lane, PORT, kind_bytes};
use super::layouts::Port as PortLayout;
use super::{Heap, PortId, finalize};
use crate::port::Port;
use crate::tagged_value::TaggedValue;

pub(crate) const PORT_BYTES: usize = kind_bytes(&PortLayout::LAYOUT);

// The words `alloc_port_over` writes are the kind's, in order.
const _: () = assert!(std::mem::offset_of!(PortLayout, id) == 8 && PORT_BYTES == 16);

impl Heap {
    /// Allocate a native port: an entry in the heap's `PortTable` holding
    /// `port`, and an object naming it (#785). An open file port is charged
    /// here, once, whichever primitive opened it: its buffer as external
    /// bytes, and its descriptor toward descriptor pressure
    /// (`Heap::charge_file_port`, #607). It gives both back when it closes.
    /// A port in memory is charged its text or bytes, from here until it
    /// closes (5e.7, #1057).
    ///
    /// An open file port's object is registered with the `FinalRegistry`
    /// (`heap/finalize.rs`): the collection that finds it dead queues it,
    /// and the drain after the collection drops the entry's `Rc`, which
    /// writes the port out and closes it when it was the last (#785).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_port(&self, port: Rc<Port>) -> TaggedValue {
        let file = port.hold_file_charge(|| self.charge_file_port());
        port.hold_memory_charge(|| self.external_bytes_handle());
        let id = self.handles.ports().insert(port, file);
        let object = self.alloc_port_over(id);
        self.handles.ports().set_owner(id, object);
        if file {
            (self.handles.finals()).register(object, finalize::FinalKind::Port, id.number());
        }
        object
    }

    /// The object of [`Self::alloc_port`], over the entry `id`.
    pub(super) fn alloc_port_over(&self, id: PortId) -> TaggedValue {
        let id = TaggedValue::fixnum(i64::from(id.number()));
        let object = self.alloc_words([PORT, id.raw()], Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(object, crate::census::imp::V_PORT, PORT_BYTES, PORT_BYTES);
        object
    }

    /// The entry the port object `tv` names, or `None` if `tv` is no port.
    #[inline(always)]
    pub(super) fn port_id(&self, tv: TaggedValue) -> Option<PortId> {
        let (_, id) = self.headered_as(tv, PORT)?;
        Some(PortId::from_number((id.load().raw() >> 3) as u32))
    }

    /// Check if value is a port
    #[inline]
    pub fn is_port(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, PORT).is_some()
    }

    /// The port `tv` is, if it is one: its `PortTable` entry's `Rc`, cloned
    /// within one access of the table, so the caller's I/O runs after the
    /// access has ended (#785).
    #[inline(always)]
    pub fn get_port(&self, tv: TaggedValue) -> Option<Rc<Port>> {
        let id = self.port_id(tv)?;
        Some(self.handles.ports().get(id, tv))
    }

    /// The heap's port objects' entries in its `PortTable`, string ports
    /// and the standard ports' included: `(gc-stats)`'s `ports` (#785).
    pub fn port_entries(&self) -> usize {
        self.handles.ports().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::trace_sentinels::collect_from;

    /// A port reads back as the one it was made over, before and after a
    /// collection, its entry's number the whole of 32 bits, and a dead one's
    /// entry goes with it.
    #[test]
    fn a_port_reads_back() {
        let mut heap = Heap::new();
        let made = [Port::new_output_string(), Port::new_output_string()];
        let ports = [0, 1].map(|i| heap.alloc_port(Rc::clone(&made[i])));
        let dead = heap.alloc_port(Port::new_output_string());
        assert!(heap.is_port(dead));
        for entries in [3, 2] {
            for (port, made) in ports.iter().zip(&made) {
                assert!(port.is_object() && heap.is_port(*port));
                assert_eq!(heap.get_object_type(*port), HeapObjectType::Port);
                assert_eq!(heap.type_name(*port), "port");
                assert!(Rc::ptr_eq(&heap.get_port(*port).unwrap(), made));
            }
            assert_eq!(heap.port_entries(), entries);
            collect_from(&mut heap, &ports);
        }
        let last = heap.alloc_port_over(PortId::from_number(u32::MAX));
        assert_eq!(heap.port_id(last), Some(PortId::from_number(u32::MAX)));
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        for other in [pair, TaggedValue::FALSE, heap.alloc_real(1e300)] {
            assert!(!heap.is_port(other) && heap.get_port(other).is_none());
        }
    }
}
