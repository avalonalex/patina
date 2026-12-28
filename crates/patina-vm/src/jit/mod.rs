//! The compiled tier: the trial J2 of `PRD/JIT_PRD.md` §9 (#1432), which is on
//! a branch of its own and in no build that ships.
//!
//! A procedure's body is compiled whole, on the program's own thread, once it
//! has been entered often enough for its size, one instruction at a time and
//! with nothing recorded about the program ([`translate`]). Compiled code runs
//! on the interpreter's frames, and leaves by *exiting*: the interpreter goes
//! on from the frame at the pc the exit names. The interpreter's loop is the
//! driver (`Running::run_compiled`): it alone enters compiled code, at a body's
//! start where a call reaches it, and past a call where a frame that compiled
//! code called returns.
//!
//! `PATINA_JIT=off` compiles nothing and `PATINA_JIT=eager` everything at its
//! first entry; `PATINA_JIT_AT=n` moves the bar, 3,000 entries times
//! instructions; `PATINA_JIT_FORM=exit` and `=exit-at-return` make code that
//! exits where it is entered, for the cost of entering and leaving.

mod code_memory;
mod helpers;
mod translate;

pub(crate) use translate::{control_bit, primitive_bit};

use crate::types::code_object::CodeRef;
use code_memory::CodeMemory;
use patina_core::tagged_value::TaggedValue;
use patina_core::{CODE_COUNT, CODE_ENTRY, CODE_SHAPE, Heap, Mutator};
use std::any::Any;
use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};
use translate::{Compiler, Form, Fragment, Input};

/// What compiled code answers: why it came back over the pc to go on at, and
/// the header of the frame that is then on top.
#[repr(C)]
pub(crate) struct Left {
    exit: u64,
    pub(crate) frame: *const patina_core::ValueSlot,
}

pub(crate) enum Exit {
    /// The interpreter runs the instruction at the pc.
    GoOn,
    /// A helper failed: its error is the machine's ([`Jit::failed`]), and the
    /// pc is past the instruction.
    Raise,
    /// The frame is a call's to a body that has not been compiled, at its start.
    Uncompiled,
}

impl Left {
    #[inline(always)]
    pub(crate) fn pc(&self) -> usize {
        self.exit as u32 as usize
    }
    #[inline(always)]
    pub(crate) fn why(&self) -> Exit {
        match (self.exit >> 32) as i64 {
            1 => Exit::GoOn,
            2 => Exit::Raise,
            _ => Exit::Uncompiled,
        }
    }
}

type Enter = unsafe extern "C" fn(
    code: u64,
    vm: *const Mutator,
    frame: *const patina_core::ValueSlot,
    word: TaggedValue,
) -> Left;

/// The functions that every machine of the process shares.
#[derive(Clone, Copy)]
struct Shared {
    enter: Enter,
    stub: u64,
    slow_call: u64,
}

fn shared() -> Option<Shared> {
    static SHARED: OnceLock<Option<Shared>> = OnceLock::new();
    *SHARED.get_or_init(|| {
        let mut compiler = Compiler::new()?;
        let mut memory = CodeMemory::new(1)?;
        let functions = vec![compiler.enter()?, compiler.stub()?, compiler.slow_call()?];
        let at = install(&mut memory, functions)?;
        // For the process's life.
        std::mem::forget(memory);
        Some(Shared {
            // SAFETY: the function compiled above, of this type's signature in
            // the platform's convention.
            enter: unsafe { std::mem::transmute::<usize, Enter>(at[0]) },
            stub: at[1] as u64,
            slow_call: at[2] as u64,
        })
    })
}

/// Put `fragments` in `memory`, each with the addresses of the others it names,
/// by the pcs they start at. Answers their addresses.
fn install(memory: &mut CodeMemory, fragments: Vec<Fragment>) -> Option<Vec<usize>> {
    let at: Vec<usize> = (fragments.iter())
        .map(|fragment| memory.place(fragment.bytes.len(), fragment.align.max(16)))
        .collect::<Option<_>>()?;
    let starts: Vec<usize> = fragments.iter().map(|fragment| fragment.start).collect();
    let parts: Vec<(usize, Vec<u8>)> = (fragments.into_iter().zip(&at))
        .map(|(fragment, &at_)| {
            let mut bytes = fragment.bytes;
            for (offset, start) in fragment.relocs {
                let i = starts.iter().position(|&s| s == start).expect("a fragment");
                bytes[offset..offset + 8].copy_from_slice(&(at[i] as u64).to_le_bytes());
            }
            (at_, bytes)
        })
        .collect();
    memory.write(&parts).then_some(at)
}

/// The most instructions of a body, and of its fragments together, that is
/// compiled.
const MOST: usize = 500;
const MOST_IN_FRAGMENTS: usize = 1000;

/// A machine's tier.
pub(crate) struct Jit {
    shared: Option<Shared>,
    /// Entries times instructions before a body is compiled.
    bar: u64,
    /// Whether the bar is a number of entries, whatever the body's size.
    by_entries: bool,
    /// How much the bar rises for each instruction compiled: a program that
    /// has compiled much already must want the next body more.
    grows: u64,
    compiled: u64,
    /// The entries that were asked of a body whose bar rose meanwhile.
    waits: rustc_hash::FxHashMap<u64, u64>,
    form: Form,
    late: bool,
    compiler: Option<Compiler>,
    memory: Option<CodeMemory>,
    /// Why the helper that compiled code came back for failed: its error, or
    /// a primitive's panic, which must not unwind through compiled code.
    pub(crate) failed: RefCell<Option<Result<patina_primitives::EvalError, Box<dyn Any + Send>>>>,
    counts: bool,
    /// The last callee that the calls' helper left to the interpreter, which
    /// may do any call: it asks no more of this one.
    refused: std::cell::Cell<TaggedValue>,
}

/// The process's counts, printed as it exits: `PATINA_JIT_STATS`.
static STATS: Mutex<Option<Stats>> = Mutex::new(None);

#[derive(Default)]
struct Stats {
    code: usize,
    bodies: usize,
    refused: usize,
    instructions: usize,
    time: std::time::Duration,
    built: std::time::Duration,
    compiled: std::time::Duration,
    in_fragments: usize,
    fragments: usize,
    exits: rustc_hash::FxHashMap<(String, usize, String), u64>,
}

impl Jit {
    pub(crate) fn new() -> Jit {
        let mode = std::env::var("PATINA_JIT").unwrap_or_default();
        let bar = match mode.as_str() {
            "off" => u64::MAX,
            "eager" => 0,
            _ => (std::env::var("PATINA_JIT_AT").ok())
                .and_then(|at| at.parse().ok())
                .unwrap_or(2000),
        };
        let form = match std::env::var("PATINA_JIT_FORM").as_deref() {
            Ok("exit") => Form::ExitAtOnce,
            Ok("exit-at-return") => Form::ExitAtReturn,
            _ => Form::Whole,
        };
        let counts = std::env::var_os("PATINA_JIT_STATS").is_some();
        if counts && STATS.lock().unwrap().replace(Stats::default()).is_none() {
            // SAFETY: a function of the program's own, which locks a static.
            unsafe { libc::atexit(print_stats) };
        }
        Jit {
            shared: (bar != u64::MAX).then(shared).flatten(),
            bar,
            by_entries: std::env::var_os("PATINA_JIT_BY_SIZE").is_none(),
            grows: (std::env::var("PATINA_JIT_GROWS").ok())
                .and_then(|n| n.parse().ok())
                .unwrap_or(2),
            compiled: 0,
            waits: Default::default(),
            form,
            late: std::env::var_os("PATINA_JIT_LATE").is_some(),
            compiler: None,
            memory: None,
            failed: RefCell::new(None),
            counts,
            refused: std::cell::Cell::new(TaggedValue::NULL),
        }
    }

    /// Give the descriptor of the code just loaded its three words.
    pub(crate) fn note_loaded(&self, heap: &Heap, code: CodeRef) {
        let Some(shared) = self.shared else {
            return;
        };
        let size = code.instructions.len();
        let count = match size {
            0 => u64::MAX,
            _ if size > MOST => u64::MAX,
            _ if self.by_entries => self.bar,
            _ => self.bar / size as u64,
        };
        // SAFETY: the descriptor just made, which its caller holds.
        unsafe {
            heap.vm_code_tier(code.desc, CODE_ENTRY).set(shared.stub);
            (heap.vm_code_tier(code.desc, CODE_SHAPE)).set(translate::shape(&code));
            heap.vm_code_tier(code.desc, CODE_COUNT).set(count);
        }
    }

    /// Whether anything is ever compiled.
    #[inline(always)]
    pub(crate) fn is_on(&self) -> bool {
        self.shared.is_some()
    }

    /// Whether `entry` is an uncompiled body's.
    #[inline(always)]
    pub(crate) fn is_stub(&self, entry: u64) -> bool {
        self.shared.is_none_or(|shared| shared.stub == entry)
    }

    /// Compile `code`, which runs as `closure`. One that cannot be is not asked
    /// about again.
    pub(crate) fn compile(&mut self, heap: &Heap, code: CodeRef, closure: TaggedValue) {
        let need = match self.bar {
            0 => 0,
            bar => bar + self.grows * self.compiled,
        };
        let had = self
            .waits
            .get(&code.desc.raw())
            .copied()
            .unwrap_or(self.bar);
        if had < need {
            self.waits.insert(code.desc.raw(), need);
            // SAFETY: the top frame's descriptor, which the frame roots.
            unsafe { heap.vm_code_tier(code.desc, CODE_COUNT).set(need - had) };
            return;
        }
        self.compiled += code.instructions.len() as u64;
        let started = std::time::Instant::now();
        let entry = self.try_compile(heap, code, closure);
        if self.counts
            && let Some(stats) = &mut *STATS.lock().unwrap()
        {
            stats.time += started.elapsed();
            if let Some(compiler) = &self.compiler {
                (stats.built, stats.compiled) = (compiler.built, compiler.compiled);
            }
            stats.code = self.memory.as_ref().map_or(0, CodeMemory::used);
            stats.instructions += code.instructions.len();
            match entry {
                Some(_) => stats.bodies += 1,
                None => stats.refused += 1,
            }
        }
        // SAFETY: the top frame's descriptor, which the frame roots.
        unsafe {
            match entry {
                Some(entry) => heap.vm_code_tier(code.desc, CODE_ENTRY).set(entry),
                None => heap.vm_code_tier(code.desc, CODE_COUNT).set(u64::MAX),
            }
        }
    }

    fn try_compile(&mut self, heap: &Heap, code: CodeRef, closure: TaggedValue) -> Option<u64> {
        let starts = translate::starts(&code.instructions);
        let all: usize = (starts.iter())
            .map(|(_, here)| here.iter().filter(|&&here| here).count())
            .sum();
        if self.counts
            && let Some(stats) = &mut *STATS.lock().unwrap()
        {
            stats.in_fragments += all;
            stats.fragments += starts.len();
        }
        if all > MOST_IN_FRAGMENTS {
            return None;
        }
        if self.compiler.is_none() {
            self.compiler = Some(Compiler::new()?);
            self.memory = Some(CodeMemory::of_a_machine()?);
        }
        let (compiler, memory) = (self.compiler.as_mut()?, self.memory.as_mut()?);
        // SAFETY: the top frame's descriptor, which the frame roots and whose
        // unit it keeps in use, and so its constants and its link table.
        let (constants, links) = unsafe {
            let parts = heap.vm_code_parts_unchecked(code.desc);
            (
                std::slice::from_raw_parts(parts.constants, parts.len),
                &*parts.links,
            )
        };
        let input = Input {
            code: &code,
            desc: code.desc,
            constants,
            links,
            global: &|link| links.get(heap, link),
            closure,
            zeros: heap.flonum_zeros().map(|zero| zero.raw() as i64),
            fill: crate::runtime::FILLS.then(crate::runtime::fill_value),
            form: self.form,
            late: self.late,
            slow_call: self.shared?.slow_call,
        };
        let live =
            crate::compiler::liveness::Liveness::where_reached(&code.instructions, code.num_regs);
        let fragments = (starts.iter())
            .map(|(start, here)| compiler.fragment(&input, &live, *start, here))
            .collect::<Option<Vec<_>>>()?;
        Some(install(memory, fragments)?[0] as u64)
    }

    /// Enter the code at `entry`, at `frame`, with `word`.
    ///
    /// # Safety
    /// `entry` is a body's address and `frame` the header of a complete frame of
    /// it, on top, which runs `word`; or a compiled return address, and `frame`
    /// the header that held it, just past the top frame, which waits for
    /// `word`. `vm` is the machine's, whose `machine` is set, and nothing else
    /// touches the stack before this answers.
    #[inline(always)]
    pub(crate) unsafe fn enter(
        &self,
        entry: u64,
        vm: &Mutator,
        frame: *const patina_core::ValueSlot,
        word: TaggedValue,
    ) -> Left {
        let Some(shared) = self.shared else {
            unreachable!("compiled code without the tier")
        };
        // SAFETY: the caller's.
        unsafe { (shared.enter)(entry, vm, frame, word) }
    }

    pub(super) fn refuses(&self, callee: TaggedValue) -> bool {
        self.refused.get() == callee
    }
    pub(super) fn refuse(&self, callee: TaggedValue) {
        self.refused.set(callee);
    }

    #[inline(always)]
    pub(crate) fn counts_exits(&self) -> bool {
        self.counts
    }

    /// Count an exit at `pc` of `code`.
    #[cold]
    pub(crate) fn count_exit(&self, code: CodeRef, pc: usize, why: &str) {
        if let Some(stats) = &mut *STATS.lock().unwrap() {
            let name = code.name.as_deref().unwrap_or("?").to_string();
            let what = (code.instructions.get(pc)).map_or(String::new(), |instruction| {
                let text = format!("{instruction:?}");
                let (kind, rest) = text.split_once(' ').unwrap_or((&text, ""));
                format!("{kind}{why} {}", rest.chars().take(50).collect::<String>())
            });
            *stats.exits.entry((name, pc, what)).or_default() += 1;
        }
    }
}

extern "C" fn print_stats() {
    let stats = STATS.lock().unwrap();
    let Some(stats) = &*stats else { return };
    eprintln!(
        "jit: {} bodies, {} refused, {} instructions, {} in {} fragments, {} B of code, \
         {:?} compiling ({:?} building, {:?} in Cranelift)",
        stats.bodies,
        stats.refused,
        stats.instructions,
        stats.in_fragments,
        stats.fragments,
        stats.code,
        stats.time,
        stats.built,
        stats.compiled
    );
    let mut exits: Vec<_> = stats.exits.iter().collect();
    exits.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
    let all: u64 = exits.iter().map(|(_, count)| **count).sum();
    eprintln!("jit: {all} exits");
    let mut kinds: rustc_hash::FxHashMap<&str, u64> = Default::default();
    for ((_, _, what), count) in &exits {
        *kinds
            .entry(what.split([' ', '{']).next().unwrap_or(""))
            .or_default() += **count;
    }
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    eprintln!("jit: kinds {kinds:?}");
    for ((name, pc, what), count) in exits.into_iter().take(25) {
        eprintln!("jit: {count:>10} of {name} at {pc}: {what}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tags and words the translator writes are core's.
    #[test]
    fn the_words_are_cores() {
        let heap = Heap::new();
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        assert_eq!(pair.raw() as i64 & 15, translate::PAIR);
        let vector = heap.alloc_vector(vec![TaggedValue::NULL]);
        assert_eq!(vector.raw() as i64 & 15, translate::VECTOR);
        assert_eq!(heap.intern_symbol("a").raw() as i64 & 15, translate::SYMBOL);
        assert_eq!(
            heap.flonum_zeros()[0].raw() as i64 & 15,
            translate::HEADERED
        );
        assert_ne!(translate::UNBOUND, TaggedValue::UNSPECIFIED.raw() as i64);
    }
}
