//! The compiled tier (`PRD/JIT_PRD.md` §5), which turns the bytecode of a
//! procedure that is entered often into machine code. It is being merged in
//! steps (#1441), behind the feature `jit`, which is off by default. So far it
//! has the parts that know nothing of bytecode, and nothing in the VM calls it.
//!
//! A *fragment* is one function of machine code. It takes the machine's words,
//! the header of a frame and one more word, and answers an *exit*: why it came
//! back, with the header of the frame that is then on top ([`Left`]). Fragments
//! go on to each other by jumps, so the native stack is never deeper than the
//! one call that entered them, and nothing ever unwinds through them.
//!
//! In the order to read them:
//!
//! - [`translate`] makes fragments. It alone names Cranelift, and it has no
//!   `unsafe` code.
//! - [`code_memory`] holds them, and makes them executable.
//! - [`enter`] calls them.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the loop calls it from step 3 of #1441 on")
)]

mod code_memory;
mod enter;
mod translate;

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
