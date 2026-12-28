//! The compiled tier (`PRD/JIT_PRD.md` §5), which turns the bytecode of a
//! procedure that is entered often into machine code. It is behind the feature
//! `jit`, which is off by default (#1441). `docs/VM_JIT.md` is the place to start.
//!
//! A *fragment* is one function of machine code. It takes the machine's words,
//! the header of a frame and one more word, and answers an *exit*: the pc that
//! the interpreter goes on at, with the header of the frame that is then on top
//! ([`Left`]). Fragments go on to each other by jumps, so the native stack is
//! never deeper than the one call that entered them, and nothing ever unwinds
//! through them.
//!
//! **The interpreter's loop is the driver.** Where a frame is at its code's
//! start, `run_bytecode` counts the entry (`Tier`), has the body compiled when
//! it is due, and enters its code (`Running::enter_compiled`). That runs until
//! an instruction it does not have, which the interpreter goes on with. In line
//! it has moves, branches, globals, variables' cells, the primitives that have
//! instructions of their own ([`marks`]), and calls of procedures that are
//! compiled too, with their returns. Closures, cells, other primitives and other
//! calls are made by Rust functions, the [`helpers`]. Each body has a fragment
//! for its start, and one for where each call that it makes comes back to. A
//! frame that compiled code pushed says so
//! (`frame_stack::compiled::RETURN`): where the interpreter returns from one,
//! the loop goes on in the caller's code (`Running::go_on_compiled`).
//!
//! `PATINA_JIT=off` compiles nothing, as `HeapConfig::max_code(0)` does for a
//! host, and `PATINA_JIT=eager` every body at its first entry, for tests: there,
//! a body that Cranelift fails on ends the process. Two more are for tests
//! ([`Switches`]). `(jit-stats)` says what a machine compiled and how often that
//! code left ([`Jit::stats`]).
//!
//! In the order to read them:
//!
//! - [`translate`] makes fragments. It alone names Cranelift, and it has no
//!   `unsafe` code.
//! - [`code_memory`] holds them, makes them executable, and gives the memory
//!   back once nothing can run them.
//! - [`enter`] calls them.
//! - [`helpers`] are what they call. They have `unsafe` code too.

mod code_memory;
mod enter;
mod helpers;
pub(crate) mod marks;
mod translate;

use crate::types::code_object::{CodeBody, CodeRef};
use crate::types::instruction::Instruction;
use code_memory::CodeMemory;
use enter::{Entry, Left};
use helpers::Failure;
use patina_core::walk::ensure_sufficient_stack;
use patina_core::{Heap, Mutator, TaggedValue, ValueSlot};
use patina_primitives::{JitStats, PrimitiveRegistry};
use std::cell::{Cell, OnceCell};
use std::time::{Duration, Instant};
use translate::{Body, Compiler};

/// Machine code for one function, which has no address yet.
#[derive(Debug)]
struct Fragment {
    /// What other fragments of the same body name it by: the pc it starts at.
    start: usize,
    bytes: Vec<u8>,
    align: usize,
    /// Each place in `bytes` that is to hold the address of a fragment, and the
    /// `start` of that one.
    addresses: Vec<(usize, usize)>,
}

/// The entries that a body is interpreted for before it is compiled (§5.9), and
/// how many more for each instruction that the machine has compiled: a program
/// that has spent much on it already must want the next body more.
const ENTRIES: u32 = 2_000;
const MORE_ENTRIES: u32 = 2;

/// The most instructions of a body that is compiled, and of its fragments
/// together: what follows a call is in more than one of them.
const MOST: usize = 500;
const MOST_IN_FRAGMENTS: usize = 1_000;

/// When a machine compiles.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Eager,
}

impl Mode {
    /// What `PATINA_JIT` says. Any other value ends the process, as one of
    /// `PATINA_GC` does.
    pub(crate) fn from_env() -> Mode {
        match std::env::var("PATINA_JIT").as_deref() {
            Ok("off") => Mode::Off,
            Ok("eager") => Mode::Eager,
            Ok("" | "on") | Err(std::env::VarError::NotPresent) => Mode::On,
            other => panic!("PATINA_JIT={other:?}: the values are `on`, `off` and `eager`"),
        }
    }
}

/// What a machine's tier is to do.
#[derive(Clone, Copy)]
pub(crate) struct Switches {
    pub(crate) mode: Mode,
    /// `PATINA_JIT_STOP=n`: compile `n` bodies, and print the last. By halving
    /// `n`, a failure is narrowed to one body.
    pub(crate) stop: Option<u64>,
    /// `PATINA_JIT_EXIT=n`: every `n`th test that compiled code makes fails,
    /// whatever it finds. So code leaves where it rarely does, and the
    /// interpreter goes on from there.
    pub(crate) exit_every: Option<u32>,
}

impl From<Mode> for Switches {
    fn from(mode: Mode) -> Switches {
        Switches {
            mode,
            stop: None,
            exit_every: None,
        }
    }
}

impl Switches {
    pub(crate) fn from_env() -> Switches {
        let count = |name| match std::env::var(name).as_deref() {
            Ok("") | Err(std::env::VarError::NotPresent) => None,
            other => match other.map(str::parse) {
                Ok(Ok(n)) if n > 0 => Some(n),
                _ => panic!("{name}={other:?}: the values are the numbers from 1"),
            },
        };
        Switches {
            mode: Mode::from_env(),
            stop: count("PATINA_JIT_STOP").map(u64::from),
            exit_every: count("PATINA_JIT_EXIT"),
        }
    }
}

/// A machine's compiled tier.
pub(crate) struct Jit {
    enter: Entry,
    stop: Option<u64>,
    /// With `Switches::exit_every`, the tests to come until one fails, which
    /// compiled code counts down.
    exit_every: Option<(Box<Cell<u32>>, u32)>,
    /// The entry of a body that has it compiled, from the first, which is 1.
    due: u32,
    /// The instructions of the bodies compiled.
    compiled: u32,
    /// What a helper failed with, until the loop that entered the code that
    /// called it has it.
    pub(crate) failure: OnceCell<Failure>,
    /// Of what compiled code left at, how often it was each of [`EXITS`].
    exits: [Cell<u64>; EXITS.len()],
    /// The instructions that compiled code left at, for a test that asks.
    #[cfg(test)]
    pub(crate) left_at: std::cell::RefCell<Option<Vec<String>>>,
    /// The bytes of each body compiled, for a test.
    #[cfg(test)]
    pub(crate) sizes: Vec<usize>,
    /// Made when the first body is compiled, since many machines compile none.
    compiler: Option<Compiler>,
    memory: CodeMemory,
    /// Whether the memory had no room for the last body.
    full: bool,
    /// The bodies compiled, those of them that are no more, and those that there
    /// was no room for, each time that they were due.
    bodies: [u64; 3],
    took: Duration,
}

/// Where compiled code leaves: at a call or a return that is the interpreter's
/// to make, at an instruction whose operands are, and past one that failed.
const EXITS: [&str; 4] = ["call-exits", "return-exits", "other-exits", "failures"];

impl Jit {
    /// A tier for a machine that is to keep `most` bytes of code at most. `None`
    /// where nothing is to be compiled, or nothing can be on this system.
    pub(crate) fn new(switches: impl Into<Switches>, most: usize) -> Option<Jit> {
        let switches = switches.into();
        let due = match switches.mode {
            // A census counts each load and store in Rust.
            _ if patina_core::census::GC_CENSUS || most == 0 => return None,
            Mode::Off => return None,
            Mode::On => ENTRIES,
            Mode::Eager => 1,
        };
        Some(Jit {
            enter: Entry::get()?,
            stop: switches.stop,
            exit_every: (switches.exit_every).map(|every| (Box::new(Cell::new(every)), every)),
            due,
            compiled: 0,
            failure: OnceCell::new(),
            exits: Default::default(),
            #[cfg(test)]
            left_at: Default::default(),
            #[cfg(test)]
            sizes: Vec::new(),
            compiler: None,
            memory: CodeMemory::new(most),
            full: false,
            bodies: [0; 3],
            took: Duration::ZERO,
        })
    }

    /// Have `code`, which was just loaded, compiled once it is due.
    pub(crate) fn note_loaded(&self, code: CodeRef) {
        if code.instructions.len() <= MOST {
            code.tier.wait_until(self.due);
        }
    }

    /// Compile `code`, whose frame is on top. Where that cannot be, it stays
    /// interpreted, and is not asked about again.
    pub(crate) fn compile(&mut self, heap: &Heap, primitives: &PrimitiveRegistry, code: CodeRef) {
        let due = match self.due {
            ENTRIES => ENTRIES + MORE_ENTRIES * self.compiled,
            due => due,
        };
        if code.tier.wait_until(due) {
            return;
        }
        // With one of its marks set, it would leave where it starts.
        let marked = heap.mutator().words().redefined() & marks::of_body(&code) != 0;
        if marked || !translate::suits(&heap.gc_attrs()) {
            return;
        }
        if self.full {
            self.bodies[2] += 1;
            return code.tier.wait_as_long_again();
        }
        if self.stop.is_some_and(|stop| self.bodies[0] >= stop) {
            return;
        }
        if self.compiler.is_none() {
            self.compiler = Compiler::new();
        }
        let Some(compiler) = &mut self.compiler else {
            return;
        };
        let from = Instant::now();
        // SAFETY: the top frame's descriptor, which the frame roots, and whose
        // unit it keeps in use, and so its constants and its link table.
        let (constants, links) = unsafe {
            let parts = heap.vm_code_parts_unchecked(code.desc);
            let constants = std::slice::from_raw_parts(parts.constants, parts.len);
            (constants, &*parts.links)
        };
        // PROBE: a name bound since it was linked has another cell.
        for k in 0..links.names().len() as patina_core::LinkIdx {
            if links.get(heap, k).is_none() {
                links.refresh(heap, k);
            }
        }
        let body = Body {
            code: &code,
            constants,
            links,
            is_itself: &|link| {
                (links.get(heap, link))
                    .and_then(|value| heap.get_vm_closure_code(value))
                    .is_some_and(|desc| desc.raw() == code.desc.raw())
            },
            caller: self.enter.caller,
            is_leaf: &|id, count| primitives.leaf(id.0 as usize, count).is_some(),
            zeros: heap.flonum_zeros(),
            stamps: heap.stamps(),
            exit_every: (self.exit_every.as_ref()).map(|(left, every)| (&**left, *every)),
        };
        // The loop that runs may be a nested one, with little of the native
        // stack left. Cranelift needs under 96 KiB for the longest body.
        let compiled = ensure_sufficient_stack(|| compiler.body(&body));
        self.took += from.elapsed();
        match compiled {
            Ok(None) => {}
            Ok(Some(fragments)) => {
                self.compiled += code.instructions.len() as u32;
                #[cfg(test)]
                self.sizes
                    .push(fragments.iter().map(|f| f.bytes.len()).sum());
                if let Some(entry) = self.memory.add(heap, &fragments) {
                    self.bodies[0] += 1;
                    code.set_entry(entry);
                    if self.stop == Some(self.bodies[0]) {
                        let at = code.source_map.iter().find_map(|(_, at)| at.as_ref());
                        let at = at.map_or("no known place".into(), ToString::to_string);
                        eprintln!("PATINA_JIT_STOP: the last body compiled is from {at}:");
                        for (pc, instruction) in code.instructions.iter().enumerate() {
                            eprintln!("{pc:4}  {instruction:?}");
                        }
                    }
                } else {
                    self.full = true;
                    self.bodies[2] += 1;
                    code.tier.wait_as_long_again();
                }
            }
            // A test's lane is to see it. Elsewhere the program is right
            // without it.
            Err(failure) => assert!(self.due != 1, "{}: {failure}", code.id),
        }
    }

    /// `body` is about to go: no frame, closure or continuation has it, so none
    /// of its code runs again.
    pub(crate) fn release(&mut self, body: &CodeBody) {
        let entry = body.tier.entry();
        if entry != 0 {
            self.bodies[1] += 1;
            if self.memory.release(entry) {
                self.full = false;
            }
        }
    }

    /// Compiled code left at `instruction`, or past it, having `failed`.
    #[inline(always)]
    pub(crate) fn note_exit(&self, instruction: &Instruction, failed: bool) {
        use Instruction::*;
        let kind = match instruction {
            _ if failed => 3,
            Call { .. } | TailCall { .. } | Apply { .. } | TailApply { .. } => 0,
            Return { .. } => 1,
            _ => 2,
        };
        self.exits[kind].set(self.exits[kind].get() + 1);
        #[cfg(test)]
        if let Some(all) = &mut *self.left_at.borrow_mut() {
            all.push(format!("{instruction:?}"));
        }
    }

    /// What `(jit-stats)` says of a machine's tier, or of a machine that has
    /// none.
    pub(crate) fn stats(tier: Option<&Jit>) -> JitStats {
        let Some(tier) = tier else {
            let can_be = Entry::get().is_some();
            return (if can_be { "off" } else { "unavailable" }, Vec::new());
        };
        let [compiled, released, refused] = tier.bodies;
        let mut stats = vec![
            ("bodies", compiled - released),
            ("bodies-compiled", compiled),
            ("bodies-refused", refused),
            ("instructions-compiled", tier.compiled.into()),
            ("block-bytes", tier.memory.bytes() as u64),
            ("block-limit", tier.memory.most() as u64),
            ("compile-us", tier.took.as_micros() as u64),
        ];
        stats.extend(EXITS.into_iter().zip(tier.exits.iter().map(Cell::get)));
        (if tier.due == 1 { "eager" } else { "on" }, stats)
    }

    /// Run the code at `entry`, and answer where it left: the pc to go on at,
    /// and the header of the frame that is on top by then.
    ///
    /// # Safety
    /// The frames of the stack are complete, and one of these holds:
    /// - `entry` is `Tier::entry` of the body of the top frame, which is at its
    ///   start: `frame` is its header, and `word` what it has for its closure;
    /// - `entry` is what the frame that just returned to the top one had for its
    ///   return address: `frame` is where its header was, and `word` its value.
    ///
    /// `vm` has the machine's words, and no reference to a word of the stack is
    /// live.
    #[inline(always)]
    pub(crate) unsafe fn enter(
        &self,
        entry: usize,
        vm: &Mutator,
        frame: *const ValueSlot,
        word: TaggedValue,
    ) -> Left {
        // SAFETY: the caller's. The code is the machine's, whose memory is
        // there while it is, and so are the constants it reads: a frame keeps
        // its descriptor. The same goes for the code of the procedures it calls.
        unsafe { self.enter.enter(entry, vm, frame, word) }
    }
}
