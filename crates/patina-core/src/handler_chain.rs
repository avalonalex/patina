//! The exception handlers in effect, as a chain that a continuation can hold.
//!
//! R7RS 6.11 makes the current exception handler part of the dynamic
//! environment, so it belongs to the continuation: SRFI 226 and Racket keep it
//! in a mark on the continuation's frames. Both backends keep the chain of them
//! in one word beside the machine's other dynamic state, and whatever has to
//! come back to an environment later keeps that word: a prompt, a wind record
//! and a captured continuation.
//!
//! Until #922 each backend had a stack of handlers, and those three kept its
//! *length*. A handler runs with itself taken off, so a length says which
//! handlers it meant only while none is running. An abort out of a handler left
//! that handler uninstalled (#922), and a capture made in one took the wrong
//! part (#1212).
//!
//! # Links
//!
//! A chain is empty or its newest [`Link`], which goes on with the chain that it
//! was put on. Nothing writes a link after it is made, so a chain that something
//! holds stays what it was.
//!
//! - `with-exception-handler` puts an [`Link::Installed`] on for its thunk.
//! - A raise puts a [`Link::Running`] on for the handler it calls. R7RS calls that
//!   one with the raise's handlers "except that the current exception handler is
//!   the outer one", and the link says which one that is.
//!
//! Each is taken off by a frame of the machine, or a continuation in the
//! tree-walker, when the call it was made for returns. A raise takes nothing off,
//! so a chain is an extension of the chain any enclosing prompt was made with, and
//! the links above that one are a delimited region's own, which
//! [`HandlerChain::region`] takes. (The one exception is a `before` thunk that a
//! jump runs: it has the handlers of the place the jump goes to, and is still
//! inside the prompts of the place it comes from.)
//!
//! A program can reach no link: they are vectors that only the machine holds.

use crate::Trace;
use crate::heap::Heap;
use crate::tagged_value::TaggedValue;

/// The exception handlers in effect at some point of a program: a word, the
/// newest link or `()` for none. See the module's documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Trace)]
pub struct HandlerChain(TaggedValue);

/// A link of a [`HandlerChain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// A `with-exception-handler` whose thunk is being called.
    Installed(TaggedValue),
    /// A raise whose handler is being called. A raise that this one makes goes to
    /// the newest handler of the chain it holds, which is empty or ends in the
    /// link that installed it, and is part of the chain this link is on.
    Running(HandlerChain),
}

/// The words of a link's vector. `HANDLER` is `()` for a running one, and
/// `OUTER` is `()` for an installed one.
const HANDLER: usize = 0;
const OUTER: usize = 1;
const REST: usize = 2;
const LENGTH: usize = 3;
const WORDS: usize = 4;

impl HandlerChain {
    /// No handler.
    pub const EMPTY: HandlerChain = HandlerChain(TaggedValue::NULL);

    /// The chain whose [`Self::word`] is `word`.
    pub fn from_word(word: TaggedValue) -> Self {
        debug_assert!(word.is_null() || word.is_vector());
        HandlerChain(word)
    }

    /// The word the chain is held by.
    pub fn word(self) -> TaggedValue {
        self.0
    }

    /// Whether the chain has no link. One that has can still have no handler:
    /// see [`Self::has_handler`].
    pub fn is_empty(self) -> bool {
        self.0.is_null()
    }

    /// How many links the chain has.
    #[inline]
    pub fn len(self, heap: &Heap) -> usize {
        if self.is_empty() {
            return 0;
        }
        let length = heap.vector_ref(self.0, LENGTH).as_fixnum();
        length.expect("a handler link's length") as usize
    }

    #[inline]
    fn put(self, heap: &Heap, link: Link) -> HandlerChain {
        let (handler, outer) = match link {
            Link::Installed(handler) => {
                debug_assert!(!handler.is_null(), "`()` marks a running handler's link");
                (handler, TaggedValue::NULL)
            }
            Link::Running(outer) => (TaggedValue::NULL, outer.0),
        };
        let length = TaggedValue::fixnum(self.len(heap) as i64 + 1);
        let words: [TaggedValue; WORDS] = [handler, outer, self.0, length];
        HandlerChain(heap.alloc_vector(words))
    }

    /// The newest link of a chain that is not empty.
    #[inline]
    fn link(self, heap: &Heap) -> Link {
        match heap.vector_ref(self.0, HANDLER) {
            handler if handler.is_null() => {
                Link::Running(HandlerChain(heap.vector_ref(self.0, OUTER)))
            }
            handler => Link::Installed(handler),
        }
    }

    /// The part of the chain that ends in the link of the current handler, or the
    /// empty chain where there is none.
    #[inline]
    fn current(self, heap: &Heap) -> HandlerChain {
        if self.is_empty() {
            return self;
        }
        match self.link(heap) {
            Link::Installed(_) => self,
            Link::Running(outer) => outer,
        }
    }

    /// Whether a raise would find a handler.
    #[inline]
    pub fn has_handler(self, heap: &Heap) -> bool {
        !self.current(heap).is_empty()
    }

    /// The chain with `handler` installed on it, for the thunk of a
    /// `with-exception-handler`.
    #[inline]
    pub fn install(self, heap: &Heap, handler: TaggedValue) -> HandlerChain {
        self.put(heap, Link::Installed(handler))
    }

    /// The handler that a raise made under this chain calls, and the chain that it
    /// runs under. `None` where the raise is unhandled.
    #[inline]
    pub fn raise(self, heap: &Heap) -> Option<(TaggedValue, HandlerChain)> {
        let current = self.current(heap);
        if current.is_empty() {
            return None;
        }
        let Link::Installed(handler) = current.link(heap) else {
            unreachable!("the current handler's link is the one that installed it");
        };
        let outer = current.rest(heap).current(heap);
        Some((handler, self.put(heap, Link::Running(outer))))
    }

    /// The chain without its newest link: what is in effect again once the call
    /// that the link was made for has returned.
    #[inline]
    pub fn rest(self, heap: &Heap) -> HandlerChain {
        debug_assert!(!self.is_empty(), "a call that put no link on");
        if self.is_empty() {
            return self;
        }
        HandlerChain(heap.vector_ref(self.0, REST))
    }

    /// The oldest `length` links of the chain, or all of a shorter one.
    pub fn oldest(self, heap: &Heap, length: usize) -> HandlerChain {
        let mut chain = self;
        for _ in length..self.len(heap) {
            chain = chain.rest(heap);
        }
        chain
    }

    /// The part of the chain that `other` is an extension of too.
    fn shared_with(self, heap: &Heap, other: HandlerChain) -> HandlerChain {
        let length = self.len(heap).min(other.len(heap));
        let (mut ours, mut theirs) = (self.oldest(heap, length), other.oldest(heap, length));
        while ours != theirs {
            (ours, theirs) = (ours.rest(heap), theirs.rest(heap));
        }
        ours
    }

    /// The links that the chain has and `base` has not, made again on `onto`: a
    /// delimited continuation's own handlers, taken off the chain of its prompt at
    /// the capture, or put on the chain of the place it is invoked at.
    ///
    /// A handler that is running in the region and was installed inside it runs
    /// under the same outer one again. One that was installed outside the region is
    /// not in it, and a raise that it makes goes to `onto`'s.
    pub fn region(self, heap: &Heap, base: HandlerChain, onto: HandlerChain) -> HandlerRegion {
        let shared = self.shared_with(heap, base).len(heap);
        let length = self.len(heap) - shared;
        let mut links = Vec::with_capacity(length);
        let mut chain = self;
        for _ in 0..length {
            links.push((chain, chain));
            chain = chain.rest(heap);
        }
        links.reverse();
        let mut region = HandlerRegion {
            base,
            onto,
            shared,
            links,
        };
        let mut newest = onto;
        for at in 0..length {
            let link = match region.links[at].0.link(heap) {
                Link::Running(outer) if outer.len(heap) > shared => {
                    Link::Running(region.links[outer.len(heap) - shared - 1].1)
                }
                Link::Running(_) => Link::Running(onto.current(heap)),
                installed => installed,
            };
            newest = newest.put(heap, link);
            region.links[at].1 = newest;
        }
        region
    }
}

/// A region's handlers made again on another chain ([`HandlerChain::region`]).
pub struct HandlerRegion {
    base: HandlerChain,
    onto: HandlerChain,
    /// The length of what the region's chain shares with `base`.
    shared: usize,
    /// For each link of the region, oldest first, the chain that ends in it and
    /// the one that ends in its copy.
    links: Vec<(HandlerChain, HandlerChain)>,
}

impl HandlerRegion {
    /// The whole region on the chain it was made on.
    pub fn newest(&self) -> HandlerChain {
        self.links.last().map_or(self.onto, |&(_, copy)| copy)
    }

    /// What `chain` is here, the one of a prompt or a wind record in the region.
    /// It is a part of the region's, or its links are made again too.
    pub fn of(&self, heap: &Heap, chain: HandlerChain) -> HandlerChain {
        let at = chain.len(heap).checked_sub(self.shared + 1);
        match at.and_then(|at| self.links.get(at)) {
            Some(&(own, copy)) if own == chain => copy,
            _ if chain == self.base => self.onto,
            _ => chain.region(heap, self.base, self.onto).newest(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(n: i64) -> TaggedValue {
        TaggedValue::fixnum(n)
    }

    /// The handlers that a raise, a raise in its handler and so on would call.
    fn answers(mut chain: HandlerChain, heap: &Heap) -> Vec<i64> {
        let mut called = Vec::new();
        while let Some((handler, under)) = chain.raise(heap) {
            called.push(handler.as_fixnum().expect("a number stands for a handler"));
            chain = under;
        }
        called
    }

    fn installed(heap: &Heap, handlers: &[i64]) -> HandlerChain {
        let install = |chain: HandlerChain, &h: &i64| chain.install(heap, n(h));
        handlers.iter().fold(HandlerChain::EMPTY, install)
    }

    #[test]
    fn a_raise_goes_to_the_newest_handler_and_its_handlers_raise_to_the_next() {
        let heap = Heap::new();
        assert_eq!(HandlerChain::EMPTY.raise(&heap), None);
        let chain = installed(&heap, &[1, 2, 3]);
        assert_eq!(answers(chain, &heap), [3, 2, 1]);
        assert!(chain.has_handler(&heap));

        let (_, under) = chain.raise(&heap).expect("a handler");
        assert_eq!(under.len(&heap), 4, "a raise takes nothing off");
        assert_eq!(under.rest(&heap), chain, "and what it put on comes off");
        // A handler that the running one installs, and a raise in that one's.
        let own = under.install(&heap, n(9));
        assert_eq!(answers(own, &heap), [9, 2, 1]);

        let (_, last) = installed(&heap, &[1]).raise(&heap).expect("a handler");
        assert!(!last.is_empty());
        assert!(!last.has_handler(&heap), "the only one is running");
        assert_eq!(last.raise(&heap), None);
    }

    #[test]
    fn the_oldest_links_are_the_chain_they_were() {
        let heap = Heap::new();
        let outer = installed(&heap, &[1, 2]);
        let (_, under) = outer.raise(&heap).expect("a handler");
        let inner = under.install(&heap, n(3));
        assert_eq!(inner.oldest(&heap, 2), outer);
        assert_eq!(inner.oldest(&heap, 3), under);
        assert_eq!(inner.oldest(&heap, 9), inner);
        assert_eq!(inner.oldest(&heap, 0), HandlerChain::EMPTY);
    }

    #[test]
    fn a_region_takes_its_own_handlers_to_another_chain() {
        let heap = Heap::new();
        let outside = installed(&heap, &[1, 2]);
        let there = installed(&heap, &[7, 8]);

        // Installed inside.
        let inner = outside.install(&heap, n(3)).install(&heap, n(4));
        let region = inner.region(&heap, outside, there);
        assert_eq!(answers(region.newest(), &heap), [4, 3, 8, 7]);
        // A prompt's chain, made between the two, and one made at the bottom.
        let between = region.of(&heap, inner.rest(&heap));
        assert_eq!(between, region.newest().rest(&heap), "the same links");
        assert_eq!(region.of(&heap, outside), there);
        assert_eq!(region.newest().oldest(&heap, 2), there);

        // Nothing installed inside.
        let empty = outside.region(&heap, outside, there);
        assert_eq!(empty.newest(), there);
        assert_eq!(empty.of(&heap, outside), there);
    }

    #[test]
    fn a_handler_running_in_a_region_raises_to_the_one_outside_it_there() {
        let heap = Heap::new();
        let outside = installed(&heap, &[1, 2]);
        let there = installed(&heap, &[7, 8]);

        // One from outside the region runs, and has installed one of its own: the
        // capture of #1212.
        let (_, running) = outside.raise(&heap).expect("a handler");
        let own = running.install(&heap, n(9));
        let region = own.region(&heap, outside, there);
        assert_eq!(answers(region.newest(), &heap), [9, 8, 7]);
        assert_eq!(answers(region.of(&heap, running), &heap), [8, 7]);

        // One from inside it runs, under one from inside and then from outside.
        let inner = outside.install(&heap, n(3)).install(&heap, n(4));
        let (_, running) = inner.raise(&heap).expect("a handler");
        let region = running.region(&heap, outside, there);
        assert_eq!(answers(region.newest(), &heap), [3, 8, 7]);
        let (_, running) = running.raise(&heap).expect("a handler");
        let region = running.region(&heap, outside, there);
        assert_eq!(answers(region.newest(), &heap), [8, 7]);

        // Taken off one chain at a capture and put on another at an invoke.
        let kept = running.region(&heap, outside, HandlerChain::EMPTY).newest();
        assert_eq!(kept.len(&heap), 4);
        assert_eq!(answers(kept, &heap), []);
        let region = kept.region(&heap, HandlerChain::EMPTY, there);
        assert_eq!(answers(region.newest(), &heap), [8, 7]);
        assert_eq!(answers(region.newest().rest(&heap), &heap), [3, 8, 7]);
    }

    #[test]
    fn a_chain_that_does_not_extend_the_prompts_is_split_where_they_part() {
        let heap = Heap::new();
        let shared = installed(&heap, &[1]);
        let prompts = shared.install(&heap, n(2)).install(&heap, n(3));
        // A `before` thunk's, which a jump runs inside that prompt.
        let thunks = shared.install(&heap, n(4)).install(&heap, n(5));
        let there = installed(&heap, &[7]);
        let region = thunks.region(&heap, prompts, there);
        assert_eq!(answers(region.newest(), &heap), [5, 4, 7]);
        assert_eq!(region.of(&heap, prompts), there);
        // A prompt that is inside that one, and not outside the thunk.
        let inner = prompts.install(&heap, n(6));
        assert_eq!(answers(region.of(&heap, inner), &heap), [6, 7]);
        // A shorter one.
        let region = shared.region(&heap, prompts, there);
        assert_eq!(region.newest(), there);
        assert_eq!(answers(region.of(&heap, inner), &heap), [6, 7]);
    }
}
