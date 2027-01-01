//! What a primitive's call finds again when the primitive has answered (#1607).

use super::VmState;
use crate::types::Depth;
use crate::types::continuation::{DynamicWindRecord, PromptFrame};
use patina_core::handler_chain::HandlerChain;
use patina_core::{GcDeferGuard, GcDriver, TaggedValue};

/// The machine where a primitive that calls back from Rust was called.
///
/// A callback that an error leaves, or a panic, leaves the machine as it was met:
/// its frames say where an error was raised, and its open extents are still to be
/// left if it goes on to abandon the form. A host's primitive may keep either to
/// itself. Then its answer is for the frame that called it, and nothing of the
/// callback is left to run.
///
/// The prompts and the extents are kept themselves, and not how many there were: a
/// callback that jumps past the primitive leaves the ones on its way first, and may
/// fail in the `after` thunk of one (#1610). The frames under it stay until the jump
/// arrives.
///
/// The words among these are held only here, beneath the primitive's context, where
/// nothing collects, as the guard says.
pub(in crate::runtime) struct PrimitiveCall {
    depth: Depth,
    handlers: HandlerChain,
    prompts: Vec<PromptFrame>,
    winds: Vec<DynamicWindRecord>,
    boundaries: usize,
    running: TaggedValue,
    /// Whether the dispatching loop has the collector's driver.
    drives: bool,
    _holding: GcDeferGuard,
}

impl PrimitiveCall {
    pub(in crate::runtime) fn of(state: &VmState) -> Self {
        let execution = &state.execution;
        PrimitiveCall {
            depth: execution.depth(),
            handlers: execution.handlers(),
            prompts: execution.prompts().to_vec(),
            winds: execution.winds().to_vec(),
            boundaries: state.reentry.len(),
            running: execution.running(),
            drives: state.driver.is_some(),
            _holding: GcDeferGuard::holding(&state.heap),
        }
    }

    /// Drop what a callback that did not return left, if the primitive went on from
    /// it. One that `answered` has, and so has one that calls back again. One that
    /// answered an error may be passing on the callback's, unless it caught a panic,
    /// which left the boundary it was called across standing.
    pub(in crate::runtime) fn settle(&self, state: &mut VmState, answered: bool) {
        let caught_a_panic = state.reentry.len() > self.boundaries;
        if caught_a_panic || (answered && state.execution.depth() > self.depth) {
            self.restore(state);
        }
    }

    #[cold]
    #[inline(never)]
    fn restore(&self, state: &mut VmState) {
        state.reentry.truncate(self.boundaries);
        state.pending_escape = None;
        state.reentry_kept = None;
        if self.drives && state.driver.is_none() {
            // The panic unwound the nested loop that had put it aside, and gave it
            // back to the carrier.
            state.driver = GcDriver::acquire(&state.heap);
        }
        state.execution.set_running(self.running);
        (state.execution).go_back_to(self.depth, self.handlers, &self.prompts, &self.winds);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Boundary;
    use super::*;

    /// The rest of the instruction that called the primitive is the caller's code's,
    /// which a collection has to find in the running slot.
    #[test]
    fn the_running_code_is_the_callers_again() {
        let mut state = VmState::on_a_fresh_heap();
        let [caller, callee] = [1, 2].map(TaggedValue::fixnum);
        state.execution.set_running(caller);
        let call = PrimitiveCall::of(&state);
        state.reentry.push(Boundary {
            id: 0,
            outside: Depth::BASE,
        });
        state.execution.set_running(callee);
        call.settle(&mut state, false);
        assert_eq!(state.execution.running(), caller);
        assert!(state.reentry.is_empty());
    }
}
