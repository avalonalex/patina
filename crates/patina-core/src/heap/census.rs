//! The heap's side of the GC census (#651, `crate::census`): each
//! allocation's kind and sizes, and the survival scan a collection runs
//! between marking and sweeping. Compiled only with the `gc-census`
//! feature.

use super::Heap;
use super::account::PAIR_SLOT_BYTES;
use super::gc::MarkBits;
use crate::census::imp::{self, Arena, Scan, Variant, string_bytes, vector_bytes};
use crate::tagged_value::TaggedValue;
use std::time::Instant;

impl Heap {
    /// Record a pair, vector or string just allocated as `value`.
    pub(super) fn census_alloc(&self, value: TaggedValue) {
        if !self.census.on {
            return;
        }
        if value.is_pair() {
            imp::set_pair_base(self.regions().data_base().get() as u64);
            imp::alloc(
                Arena::Pair,
                self.census_granule(value),
                Variant(0),
                0,
                PAIR_SLOT_BYTES as u64,
                16,
                false,
            );
        } else if value.is_vector() {
            // Its slot its start granule, beside the pairs (5d.2, #1056).
            let len = self.vector_len(value);
            imp::set_pair_base(self.regions().data_base().get() as u64);
            imp::alloc_at(
                Arena::Pair,
                self.census_granule(value),
                Arena::Vector,
                Variant(0),
                len,
                super::vector_bytes(len) as u64,
                vector_bytes(len),
                false,
            );
        } else if value.is_string() {
            // As a vector's (5d.3).
            let len = self.string_char_len(value);
            imp::set_pair_base(self.regions().data_base().get() as u64);
            imp::alloc_at(
                Arena::Pair,
                self.census_granule(value),
                Arena::String,
                Variant(0),
                len,
                super::string_bytes(len) as u64,
                string_bytes(len),
                false,
            );
        }
    }

    /// Record the code descriptor `desc` just allocated, of `n` constants,
    /// charged `bytes` (5c.3, #1055): its slot its start granule in the
    /// blocks, as a pair's, and its counts the object variant it was
    /// before it moved, with §6's bytes, and no `Drop`.
    pub(super) fn census_alloc_code(&self, desc: TaggedValue, n: usize, bytes: usize) {
        if !self.census.on {
            return;
        }
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(desc),
            Arena::Object,
            Variant(imp::V_CODE),
            n,
            bytes as u64,
            48 + 8 * n as u64,
            false,
        );
    }

    /// Record the VM closure `closure` just allocated, of `n` free
    /// variables, charged `bytes` (5c.4, #1055): its slot its start granule
    /// in the blocks, as a descriptor's, and its counts the object variant
    /// it was before it moved, with §6's bytes, `8 + 8n` with no header,
    /// and no `Drop`.
    pub(super) fn census_alloc_closure(&self, closure: TaggedValue, n: usize, bytes: usize) {
        if !self.census.on {
            return;
        }
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(closure),
            Arena::Object,
            Variant(imp::V_CLOSURE),
            n,
            bytes as u64,
            8 + 8 * n as u64,
            false,
        );
    }

    /// Record the block object `object` just allocated, charged `bytes`
    /// (5c.5, #1055), of a fixed size, `headered` in §6: its slot
    /// its start granule, its counts those of `variant`, the object variant
    /// it was before it moved, and no `Drop`.
    pub(super) fn census_alloc_block(
        &self,
        object: TaggedValue,
        variant: usize,
        bytes: usize,
        headered: usize,
    ) {
        if !self.census.on {
            return;
        }
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(object),
            Arena::Object,
            Variant(variant),
            0,
            bytes as u64,
            headered as u64,
            false,
        );
    }

    /// Record the block object `object` of `len` values just allocated, a
    /// record or a `values` object (5d.5, #1056), as
    /// [`Self::census_alloc_block`] does one of a fixed size.
    pub(super) fn census_alloc_run(&self, object: TaggedValue, variant: usize, len: usize) {
        if !self.census.on {
            return;
        }
        let headered = 8 + 8 * len as u64;
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(object),
            Arena::Object,
            Variant(variant),
            len,
            headered.next_multiple_of(16),
            headered,
            false,
        );
    }

    /// The census's slot of the pair `value`: its granule's number in the
    /// data (5b.5, #1054).
    fn census_granule(&self, value: TaggedValue) -> u32 {
        let address = patina_gc::Address::of_word(value.to_word()).get();
        ((address - self.regions().data_base().get()) / 16) as u32
    }

    /// Classify every occupied slot as live or dead, young or old, before
    /// the sweep frees the dead, and record the collection.
    pub(super) fn census_collection(&self, marks: &MarkBits) {
        if !self.census.on {
            return;
        }
        let start = Instant::now();
        let mut scan = Scan::default();
        // A pair's slot is its granule in the data since pairs moved into
        // the blocks (5b.5, #1054), and the slots are the committed
        // granules; its mark is the collector's, as the sweep reads it.
        let data = self.regions().data_base().get() as u64;
        let granules = self.region.as_ref().map_or(0, |region| {
            region.spaces().pool().committed_blocks() as usize
                * patina_gc::space::blocks::GRANULES_PER_BLOCK
        });
        imp::scan_arena(
            &mut scan,
            Arena::Pair,
            granules,
            |i| {
                let at = data + 16 * i as u64;
                // A large object is a vector (5d.2, #1056), a string (5d.3),
                // a record (5d.5) or an object with a header (5d.3), whose
                // run only a word of its own tag names.
                let regions = self.regions();
                let block = regions.block_of(patina_gc::Address::new(at as usize));
                let large = block.is_some_and(|block| {
                    regions.entry(block).space() == patina_gc::space::blocks::space_id::LOS
                });
                let tags: &[u64] = if large {
                    &[0b100, 0b101, 0b0111, 0b1111]
                } else {
                    &[0b011]
                };
                tags.iter().any(|tag| {
                    let word = patina_gc::Word::from_raw(at | tag);
                    // SAFETY: a word only `survives` reads, which asks the
                    // collector whether the granule starts a marked object;
                    // the census asks only of a granule it recorded an
                    // object in.
                    let object = unsafe { TaggedValue::from_word(word) };
                    self.survives(marks, object)
                })
            },
            |_| unreachable!("recorded at allocation"),
        );
        scan.scan_us = start.elapsed().as_micros() as u64;
        imp::collected(scan);
    }
}
