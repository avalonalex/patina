//! The one wrapper every table the heap keeps in Rust takes (#687, addition
//! C3; `PRD/GC_PRD.md` §18.2, rule 9, and §18.6): [`HeapTable`], patina-gc's since 5a.3
//! (#1053), which moved it there with the root set that holds one, and
//! re-exported here at the path it had. Its `Trace` stays core's
//! (`heap/trace.rs`).
//!
//! The redesign gives each heap tables that Rust owns and more than one
//! owner reaches: the handle table, its standard port parameters, the root
//! set, the literal pool, the `PortTable` and the `FinalRegistry` (stage 4a,
//! #785; the registry's young and old lists at 5a), the namespaces'
//! placeholder stores and the heap's list of them (4b, #836), the
//! `CodeStore` (4e.2, #942) and the `HostPayloadTable` (4f.2, #987) now,
//! then the thread table (9).
//! Under N carriers each needs a lock. Behind one wrapper from the start,
//! that is one change in one place, not a hunt through every table for the
//! cells it picked.
//!
//! The tables only the heap itself reaches joined at 5e.2 (#1057), when
//! allocation took a shared heap: `intern_table`, `core_syntax_table`, the
//! scope-set table (4c, #788), the document tables (4c, #791) and the heap's
//! primitives. They were plain fields under the heap's borrow until then
//! (decision 18 on #782).

pub use patina_gc::HeapTable;
