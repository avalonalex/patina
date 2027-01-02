//! The log of the code that the VM loads: `PATINA_CODE_LOG=<file>` has every
//! unit, a library's as a program's, written to the end of the file (#1640).
//!
//! Two expanders, or two builds, can be compared by it: what a program means
//! is in its code, and the names that an expander makes up for local variables
//! are not. `scripts/syntax_case/walk.py code` does so.
//!
//! ```text
//! RUN 4711
//! UNIT
//! CODE 0 "" Fixed(0) regs=2
//!   MakeClosure  r1 ← closure(k0, []) CODE 1
//!   Define       globals[f<?72aaf1ec8f>] ← r1
//!   …
//! CODE 1 "" Fixed(2) regs=7
//!   …
//! BINDS 72aaf1ec8f 72aaf1ecaf
//! ```
//!
//! A `CODE` is one procedure of its unit, `0` the unit's own code. A global
//! operand is the name that it was written with and its binding: the address of
//! the cell, with `!` before it if nothing is in it, or `?` and the address of
//! the record while the name is not bound yet, or `byname` where the name is
//! looked up at each use. A `BINDS` line says which cell such a record got, when
//! it did. A list, a vector or a string among the constants has its address
//! after it, and an identifier its scopes, which tell it from a symbol.

use crate::heap::Heap;
use crate::link_table::{LinkIdx, LinkTable};
use std::fs::File;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

fn file() -> Option<&'static Mutex<File>> {
    static FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("PATINA_CODE_LOG").filter(|path| !path.is_empty())?;
        let mut options = std::fs::OpenOptions::new();
        match options.create(true).append(true).open(&path) {
            Ok(mut file) => {
                let _ = file.write_all(format!("RUN {}\n", std::process::id()).as_bytes());
                Some(Mutex::new(file))
            }
            Err(error) => {
                eprintln!("patina: PATINA_CODE_LOG={}: {error}", path.display());
                None
            }
        }
    })
    .as_ref()
}

/// Whether there is a log. Ask before making what goes into it.
#[inline]
pub fn enabled() -> bool {
    file().is_some()
}

/// Write `lines` to the end of the log, in one write, so that processes that
/// share a file do not mix their lines.
pub fn write(lines: &str) {
    if let Some(file) = file() {
        let mut file = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = file.write_all(lines.as_bytes());
    }
}

/// Operand `k` of a linked table as the log has it: its name and its binding.
pub fn operand(links: &LinkTable, heap: &Heap, k: LinkIdx) -> String {
    format!("{}<{}>", links.name(k), links.binding(heap, k))
}
