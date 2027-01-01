//! Scope sets for macro hygiene
//!
//! An identifier carries the *scopes* it has come through, as in Matthew
//! Flatt's "Binding as Sets of Scopes" (POPL 2016). There are two kinds:
//! - a **binding form's** scope ([`ScopeId::fresh`]), on the identifiers that
//!   stand in a `lambda`, a body or a `let-syntax`;
//! - an **expansion's** scope ([`ScopeId::fresh_expansion`]), on the
//!   identifiers that one use of a macro took from its template.
//!
//! What a reference names is decided as psyntax decides it (Dybvig, Hieb and
//! Bruggeman, "Syntactic Abstraction in Scheme", 1993): an expansion's scope is
//! its *mark*, and a binding form's its *rib*. Flatt's rule was the one here
//! until #1447, and `scope_resolve.rs` says what it got wrong.
//!
//! - **[`ScopeId`]**: one scope. A larger one was made later.
//! - **[`ScopeSet`]**: the scopes an identifier carries, oldest first.
//! - **The lookup rule** ([`ScopeSet::binds`]): a binder captures a reference
//!   if the reference carries the binder's *newest* scope, and both carry the
//!   same expansions' scopes up to that one. Of several such binders, the one
//!   whose newest scope is newest wins.
//!
//! No identifier is renamed: one name can have many bindings, told apart by
//! their scopes.
//!
//! ## Example
//!
//! ```scheme
//! (let ((x 'outer))                        ; binds x at {S2}
//!   (let-syntax ((m (syntax-rules ()       ; the template stands in {S2}
//!                     ((_) x))))
//!     (let ((x 'inner))                    ; binds x at {S2, S4, S6}
//!       (m))))                             ; gives x at {S2, S9}
//! ```
//!
//! `S4` is the scope of the `let-syntax` body, and `S9` that of the expansion
//! of `(m)`: an expansion's is an odd number. The reference at `{S2, S9}` does
//! not carry `S6`, the newest scope of the inner `x`, so the inner one does not
//! capture it. It carries `S2`, and neither has an expansion's scope up to
//! there, so it names the outer.

use smallvec::SmallVec;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many scopes were made, plus one: the next one's place in the order.
/// One counter for both kinds, so that of any two scopes the larger was made
/// later.
static SCOPE_COUNTER: AtomicUsize = AtomicUsize::new(1);

/// The low bits of a scope's number, which say what it is. Bit 0 is set in a
/// mark. Bit 1 tells the two marks of a step apart, and a splicing form's rib
/// from any other: only [`Scope`] makes one with it set.
const KIND_BITS: u32 = 2;
const MARK: usize = 1;
const SECOND_KIND: usize = 2;

// Thread-local storage for scope origins (for debugging)
thread_local! {
    static SCOPE_ORIGINS: RefCell<HashMap<usize, &'static str>> = RefCell::new(HashMap::new());
}

/// One scope: a binding form's, or one expansion's of a macro.
///
/// Each binding form (`lambda`, a body, `let-syntax`) and each expansion makes
/// a fresh one. They are numbered in the order they are made, and an
/// expansion's is odd. Scope 0 is reserved for the top level. The scopes of
/// syntax objects ([`Scope`]) have numbers of the same counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeId(pub usize);

impl ScopeId {
    /// A fresh scope for a binding form.
    pub fn fresh() -> Self {
        ScopeId(SCOPE_COUNTER.fetch_add(1, Ordering::Relaxed) << KIND_BITS)
    }

    /// A fresh scope for one expansion of a macro.
    pub fn fresh_expansion() -> Self {
        ScopeId(Self::fresh().0 | MARK)
    }

    /// Whether this is an expansion's scope, and not a binding form's.
    #[inline]
    pub fn is_expansion(self) -> bool {
        self.0 & MARK != 0
    }

    /// Create a fresh scope ID with origin tracking (for debugging)
    ///
    /// The origin string describes where/why this scope was created.
    /// Examples: "lambda", "let-syntax", "macro:my-or"
    pub fn fresh_with_origin(origin: &'static str) -> Self {
        let id = Self::fresh();
        SCOPE_ORIGINS.with(|origins| {
            origins.borrow_mut().insert(id.0, origin);
        });

        // Print if macro debug is enabled
        if crate::macro_debug::is_enabled() {
            println!("[SCOPE] Created {} for '{}'", id, origin);
        }

        id
    }

    /// Get the origin of a scope (if it was created with origin tracking)
    pub fn origin(&self) -> Option<&'static str> {
        SCOPE_ORIGINS.with(|origins| origins.borrow().get(&self.0).copied())
    }

    /// The empty/top-level scope (scope 0)
    pub const TOP_LEVEL: ScopeId = ScopeId(0);

    /// Get the raw scope ID value
    pub fn as_usize(&self) -> usize {
        self.0
    }
}

impl std::fmt::Display for ScopeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "S{}", self.0)
    }
}

/// A scope of a syntax object (`heap/syntax_sets.rs`, #1640): what the
/// expander puts on one, by the rules of `PRD/macro/SYNTAX_CASE_DESIGN.md`,
/// "Scopes, marks and ribs". A **rib** stands for a place that binds names,
/// and a **mark** for the start or the end of one macro step.
///
/// The end of a step knows its start, since where it meets it both are gone.
/// So this is a [`ScopeId`] and a second one, which only an end has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    id: ScopeId,
    /// An end's start, and [`ScopeId::TOP_LEVEL`] in any other, and in the
    /// end of a step that nobody made.
    start: ScopeId,
}

impl Scope {
    /// No scope: what a free entry of a table has.
    pub(crate) const NONE: Scope = Scope {
        id: ScopeId::TOP_LEVEL,
        start: ScopeId::TOP_LEVEL,
    };

    fn without_start(id: ScopeId) -> Self {
        Scope {
            id,
            start: ScopeId::TOP_LEVEL,
        }
    }

    /// A fresh rib: for the formals of a `lambda`, a body, the keywords of a
    /// `let-syntax`.
    pub fn rib() -> Self {
        Self::without_start(ScopeId::fresh())
    }

    /// A fresh rib of a splicing form, which a definition is not filed
    /// under.
    pub fn splicing_rib() -> Self {
        Self::without_start(ScopeId(ScopeId::fresh().0 | SECOND_KIND))
    }

    /// The start of a fresh macro step, for the whole use.
    pub fn start() -> Self {
        Self::without_start(ScopeId(ScopeId::fresh().0 | MARK))
    }

    /// The end of the step that began with `start`, for the whole result:
    /// made once the transformer has returned.
    ///
    /// # Panics
    ///
    /// Where `start` is no start.
    pub fn end_of(start: Scope) -> Self {
        assert!(
            start.id.0 & (MARK | SECOND_KIND) == MARK,
            "the end of {}, which is no start",
            start.id
        );
        Scope {
            start: start.id,
            ..Self::lone_end()
        }
    }

    /// The end of a step that nobody made: the mark of an identifier that
    /// `generate-identifier` makes.
    pub fn lone_end() -> Self {
        Self::without_start(ScopeId(ScopeId::fresh().0 | MARK | SECOND_KIND))
    }

    /// Its number.
    #[inline]
    pub fn id(self) -> ScopeId {
        self.id
    }

    /// The start that this end takes off.
    #[inline]
    pub(crate) fn takes_off(self) -> Option<ScopeId> {
        (self.start != ScopeId::TOP_LEVEL).then_some(self.start)
    }

    /// Whether it is a mark, and not a rib.
    #[inline]
    pub(crate) fn is_mark(self) -> bool {
        self.id.0 & MARK != 0
    }

    /// Whether it is a splicing form's rib.
    #[inline]
    pub(crate) fn is_splicing_rib(self) -> bool {
        self.id.0 & (MARK | SECOND_KIND) == SECOND_KIND
    }
}

/// A set of scopes that an identifier carries
///
/// Identifiers accumulate scopes as they pass through binding forms.
/// An identifier introduced at top-level has an empty scope set.
///
/// This implementation uses SmallVec to store up to 3 scopes inline (24 bytes),
/// avoiding heap allocation for the common case. Scopes are kept sorted, which
/// is the order they were made in, and the order they were put on the
/// identifier: `scope_resolve.rs` says why the lookup rule can rely on that.
///
/// # Future Optimization Opportunities
///
/// TODO: Current size is 40 bytes. Could potentially reduce further:
/// - Use a bitset for small scope IDs (would need scope ID recycling)
/// - Use Rc-sharing for common scope sets (many identifiers share same scopes)
/// - Use u32 for ScopeId instead of usize (4B vs 8B per scope)
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ScopeSet {
    // Inline storage for up to 3 scopes (most identifiers have 0-3 scopes),
    // kept sorted: `binds`, `is_subset_of` and `largest` rely on it
    scopes: SmallVec<[ScopeId; 3]>,
}

/// The expansions' scopes among `scopes`.
fn expansions(scopes: &[ScopeId]) -> impl Iterator<Item = &ScopeId> {
    scopes.iter().filter(|scope| scope.is_expansion())
}

impl ScopeSet {
    /// Create an empty scope set (for top-level identifiers)
    pub fn new() -> Self {
        ScopeSet {
            scopes: SmallVec::new(),
        }
    }

    /// Create a scope set with a single scope
    pub fn singleton(scope: ScopeId) -> Self {
        let mut scopes = SmallVec::new();
        scopes.push(scope);
        ScopeSet { scopes }
    }

    /// Add a scope to the set (returns new set, original unchanged)
    pub fn with_scope(&self, scope: ScopeId) -> Self {
        if self.contains(&scope) {
            return self.clone();
        }
        let mut scopes = self.scopes.clone();
        // Insert in sorted order
        let pos = scopes.binary_search(&scope).unwrap_or_else(|p| p);
        scopes.insert(pos, scope);
        ScopeSet { scopes }
    }

    /// Add a scope to this set (mutates in place)
    pub fn add_scope(&mut self, scope: ScopeId) {
        if !self.contains(&scope) {
            let pos = self.scopes.binary_search(&scope).unwrap_or_else(|p| p);
            self.scopes.insert(pos, scope);
        }
    }

    /// Remove a scope from the set (returns new set, original unchanged)
    pub fn without_scope(&self, scope: ScopeId) -> Self {
        let mut scopes = self.scopes.clone();
        if let Ok(pos) = scopes.binary_search(&scope) {
            scopes.remove(pos);
        }
        ScopeSet { scopes }
    }

    /// Flip (toggle) a scope in the set (returns new set, original unchanged)
    ///
    /// This is the key operation for macro hygiene (Racket-style):
    /// - If scope is present, removes it
    /// - If scope is absent, adds it
    ///
    /// Used during macro expansion:
    /// 1. Before expansion: flip macro scope on input (adds to all identifiers)
    /// 2. After expansion: flip macro scope on output
    ///    - Use-site identifiers (from input): had scope added, now removed
    ///    - Introduced identifiers (from template): didn't have scope, now added
    ///
    /// This distinguishes introduced vs use-site identifiers using only scopes.
    pub fn flip_scope(&self, scope: ScopeId) -> Self {
        let mut scopes = self.scopes.clone();
        match scopes.binary_search(&scope) {
            Ok(pos) => {
                scopes.remove(pos);
            }
            Err(pos) => {
                scopes.insert(pos, scope);
            }
        }
        ScopeSet { scopes }
    }

    /// Whether every scope of this set is in `other`.
    ///
    /// Not what decides whether a binding captures a reference, since #1447:
    /// that is [`binds`](Self::binds).
    ///
    /// Since both sets are sorted, we can use a merge-like algorithm in O(n+m).
    pub fn is_subset_of(&self, other: &ScopeSet) -> bool {
        // Empty set is subset of everything
        if self.scopes.is_empty() {
            return true;
        }
        // Non-empty can't be subset of empty
        if other.scopes.is_empty() {
            return false;
        }

        // Merge-style comparison on sorted arrays
        let mut self_iter = self.scopes.iter();
        let mut other_iter = other.scopes.iter();
        let mut self_curr = self_iter.next();
        let mut other_curr = other_iter.next();

        while let (Some(s), Some(o)) = (self_curr, other_curr) {
            match s.cmp(o) {
                std::cmp::Ordering::Equal => {
                    // Found match, advance both
                    self_curr = self_iter.next();
                    other_curr = other_iter.next();
                }
                std::cmp::Ordering::Less => {
                    // self has element not in other -> not a subset
                    return false;
                }
                std::cmp::Ordering::Greater => {
                    // other has element self doesn't need, advance other
                    other_curr = other_iter.next();
                }
            }
        }

        // If we exhausted self, it's a subset. If self has remaining, it's not.
        self_curr.is_none()
    }

    /// Whether a binder at these scopes captures a reference at `reference`:
    /// the reference carries this set's newest scope, and the two carry the
    /// same expansions' scopes up to it. The rule of `scope_resolve.rs`, which
    /// says why.
    ///
    /// A binder with no scopes captures every reference.
    ///
    /// Asked of every binding that a scoped reference is resolved against, on
    /// the tree-walker at each read of a variable, so it allocates nothing.
    #[inline]
    pub fn binds(&self, reference: &ScopeSet) -> bool {
        let Some((newest, older)) = self.scopes.split_last() else {
            return true;
        };
        // From the newest end, where a reference to a binding nearby has it.
        let not_newer = |scope: &ScopeId| scope <= newest;
        match reference.scopes.iter().rposition(not_newer) {
            Some(at) if reference.scopes[at] == *newest => {
                expansions(older).eq(expansions(&reference.scopes[..at]))
            }
            _ => false,
        }
    }

    /// The scopes of this set that were made before `scope`.
    pub fn older_than(&self, scope: ScopeId) -> Self {
        let older = self.scopes.iter().copied().take_while(|s| *s < scope);
        ScopeSet {
            scopes: older.collect(),
        }
    }

    /// Check if the scope set is empty
    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    /// Get the number of scopes
    pub fn len(&self) -> usize {
        self.scopes.len()
    }

    /// The bytes this set holds outside itself: none while its scopes fit
    /// inline, its spilled buffer once they do not. For the heap's byte
    /// account (`heap/account.rs`), which charges an identifier for it.
    pub fn heap_bytes(&self) -> usize {
        if self.scopes.spilled() {
            self.scopes.capacity() * std::mem::size_of::<ScopeId>()
        } else {
            0
        }
    }

    /// The largest scope in the set, the newest: the one a reference has to
    /// carry for a binder at this set to capture it ([`binds`](Self::binds)),
    /// so what a scoped binding is indexed under (`scope_index::ScopeIndex`).
    #[inline]
    pub fn largest(&self) -> Option<&ScopeId> {
        self.scopes.last()
    }

    /// The scope of the expansion whose template introduced a *top-level*
    /// (namespace) definition at this identity: its largest scope.
    ///
    /// Holds because scopes are minted in increasing order (`ScopeId::fresh`,
    /// a process-wide counter), sets are kept sorted, an expansion's own
    /// scope is minted after every scope its template already carried, a
    /// pass-through identifier's set is unchanged by an expansion, and at
    /// namespace level no desugarer walk adds a scope after expansion:
    /// `scope_forms` runs only where a form with a scope is entered, a body or
    /// a local syntax form, and the scope of a splicing one is stripped from
    /// define targets (`spliced_definition_scopes`).
    ///
    /// **Namespace-level only.** A frame's introduced define carries its
    /// body's binding scope, minted later, as a keyword that a template defines
    /// in a body does (#1508), and a splicing keyword its `let-syntax` scope: do
    /// not apply this to any of them. Stored nowhere (#834, ruling D9); 5c's
    /// live-scope test (#789) asks it of an identity.
    pub fn introducing_scope(&self) -> Option<ScopeId> {
        self.largest().copied()
    }

    /// Check if a specific scope is in the set
    pub fn contains(&self, scope: &ScopeId) -> bool {
        self.scopes.binary_search(scope).is_ok()
    }

    /// Iterate over the scopes
    pub fn iter(&self) -> impl Iterator<Item = &ScopeId> {
        self.scopes.iter()
    }

    /// Convert to a sorted vector (for consistent display/comparison)
    /// Note: already sorted internally, so this is just a copy
    pub fn to_sorted_vec(&self) -> Vec<ScopeId> {
        self.scopes.to_vec()
    }

    /// Format the scope set with origin information for debugging
    ///
    /// Example output: `{S1(lambda), S2(let-syntax), S3(macro:my-or)}`
    pub fn format_with_origins(&self) -> String {
        use std::fmt::Write;
        let mut buf = String::new();
        buf.push('{');
        for (i, scope) in self.scopes.iter().enumerate() {
            if i > 0 {
                buf.push_str(", ");
            }
            write!(buf, "{}", scope).unwrap();
            if let Some(origin) = scope.origin() {
                write!(buf, "({})", origin).unwrap();
            }
        }
        buf.push('}');
        buf
    }
}

impl std::fmt::Display for ScopeSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{{")?;
        for (i, scope) in self.scopes.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{}", scope)?;
        }
        write!(f, "}}")
    }
}

impl From<HashSet<ScopeId>> for ScopeSet {
    fn from(set: HashSet<ScopeId>) -> Self {
        let mut scopes: SmallVec<[ScopeId; 3]> = set.into_iter().collect();
        scopes.sort();
        ScopeSet { scopes }
    }
}

impl std::iter::FromIterator<ScopeId> for ScopeSet {
    fn from_iter<I: IntoIterator<Item = ScopeId>>(iter: I) -> Self {
        let mut scopes: SmallVec<[ScopeId; 3]> = iter.into_iter().collect();
        scopes.sort();
        // Remove duplicates (stable sort + dedup)
        scopes.dedup();
        ScopeSet { scopes }
    }
}

impl From<ScopeSet> for HashSet<ScopeId> {
    fn from(scope_set: ScopeSet) -> Self {
        scope_set.scopes.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[usize]) -> ScopeSet {
        ids.iter().map(|&id| ScopeId(id)).collect()
    }

    /// Of two scopes the one made later is larger, of whichever kinds the two
    /// are, and a scope says its kind. The lookup rule rests on both.
    #[test]
    fn a_later_scope_is_larger_and_knows_its_kind() {
        let made = [
            ScopeId::fresh(),
            ScopeId::fresh_expansion(),
            ScopeId::fresh_expansion(),
            ScopeId::fresh(),
            ScopeId::fresh_expansion(),
        ];
        assert!(made.is_sorted_by(|a, b| a < b), "{made:?}");
        assert_eq!(
            made.map(ScopeId::is_expansion),
            [false, true, true, false, true]
        );
        assert!(!ScopeId::TOP_LEVEL.is_expansion());
    }

    /// A binder captures what carries its newest scope, if the two came out of
    /// the same expansions before it: even numbers are binding forms' scopes
    /// here, and odd ones expansions'.
    #[test]
    fn a_binder_captures_by_its_newest_scope_and_the_expansions_below_it() {
        let binds = |binder: &[usize], reference: &[usize]| set(binder).binds(&set(reference));

        // The same place, and one further in.
        assert!(binds(&[2], &[2]));
        assert!(binds(&[2], &[2, 4, 7, 8]));
        // Not one outside the form.
        assert!(!binds(&[4], &[2]));
        assert!(!binds(&[2, 4], &[2]));
        assert!(!binds(&[4], &[]));

        // The reference came out of an expansion that the binder had not come
        // out of, before the form was entered, and the other way about.
        assert!(!binds(&[4], &[1, 4]));
        assert!(!binds(&[1, 4], &[4]));
        assert!(!binds(&[1, 8], &[3, 8]));
        assert!(binds(&[1, 4], &[1, 4]));
        assert!(!binds(&[1, 3, 4], &[1, 4]));
        assert!(!binds(&[3, 4], &[1, 3, 4]));
        // One that ran later is no matter.
        assert!(binds(&[4], &[4, 5]));
        assert!(binds(&[1, 4], &[1, 4, 5, 6]));

        // The binding forms around the two decide nothing: the binder was
        // written further in, or the reference was.
        assert!(binds(&[2, 6], &[6]));
        assert!(binds(&[6], &[2, 4, 6]));
        assert!(binds(&[1, 2, 6], &[1, 4, 6]));

        // A definition that an expansion made, whose newest scope is the
        // expansion's.
        assert!(binds(&[2, 3], &[2, 3, 6]));
        assert!(!binds(&[2, 3], &[2, 5]));
        assert!(!binds(&[1, 5], &[5]));

        // Without scopes a binder captures everything, and a reference without
        // scopes is captured by nothing else.
        assert!(binds(&[], &[]));
        assert!(binds(&[], &[1, 2]));
        assert!(!binds(&[2], &[]));
    }

    /// The introducing scope is the set's largest, whatever order its scopes
    /// were added in, and no scope for the empty set (#834, ruling D9).
    #[test]
    fn the_introducing_scope_is_the_largest() {
        let set = ScopeSet::from_iter([ScopeId(7), ScopeId(3), ScopeId(11), ScopeId(5)]);
        assert_eq!(set.introducing_scope(), Some(ScopeId(11)));
        assert_eq!(set.introducing_scope(), set.largest().copied());
        assert_eq!(
            ScopeSet::singleton(ScopeId(4)).introducing_scope(),
            Some(ScopeId(4))
        );
        assert_eq!(ScopeSet::new().introducing_scope(), None);
    }

    #[test]
    fn test_scope_set_subset() {
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);
        let s3 = ScopeId(3);

        let set_1 = ScopeSet::singleton(s1);
        let set_12 = ScopeSet::from_iter([s1, s2]);
        let set_123 = ScopeSet::from_iter([s1, s2, s3]);

        // {S1} ⊆ {S1, S2} - true
        assert!(set_1.is_subset_of(&set_12));

        // {S1} ⊆ {S1, S2, S3} - true
        assert!(set_1.is_subset_of(&set_123));

        // {S1, S2, S3} ⊆ {S1, S2} - false (S3 not in right side)
        assert!(!set_123.is_subset_of(&set_12));

        // {S1, S2} ⊆ {S1, S2} - true (equal sets)
        assert!(set_12.is_subset_of(&set_12));
    }

    #[test]
    fn test_hygiene_example() {
        // The example of this module's header.
        let outer = set(&[2]);
        let inner = set(&[2, 4, 6]);
        let introduced = set(&[2, 9]);
        assert!(outer.binds(&introduced));
        assert!(!inner.binds(&introduced));
        // An `x` written beside the use of the macro names the inner one.
        let written = set(&[2, 4, 6, 8]);
        assert!(outer.binds(&written) && inner.binds(&written));
        assert!(inner.largest() > outer.largest());
    }

    #[test]
    fn test_scope_set_operations() {
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);

        let empty = ScopeSet::new();
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);

        let with_s1 = empty.with_scope(s1);
        assert!(!with_s1.is_empty());
        assert_eq!(with_s1.len(), 1);
        assert!(with_s1.contains(&s1));

        let with_s1_s2 = with_s1.with_scope(s2);
        assert_eq!(with_s1_s2.len(), 2);
        assert!(with_s1_s2.contains(&s1));
        assert!(with_s1_s2.contains(&s2));

        let back_to_s1 = with_s1_s2.without_scope(s2);
        assert_eq!(back_to_s1.len(), 1);
        assert!(back_to_s1.contains(&s1));
        assert!(!back_to_s1.contains(&s2));
    }

    #[test]
    fn test_display() {
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);

        assert_eq!(format!("{}", s1), "S1");
        assert_eq!(format!("{}", ScopeSet::new()), "{}");
        assert_eq!(format!("{}", ScopeSet::singleton(s1)), "{S1}");

        let set = ScopeSet::from_iter([s1, s2]);
        let display = format!("{}", set);
        // Should be sorted: {S1, S2}
        assert_eq!(display, "{S1, S2}");
    }

    #[test]
    fn test_flip_scope() {
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);

        // Start with empty set
        let empty = ScopeSet::new();
        assert!(!empty.contains(&s1));

        // Flip adds when absent
        let with_s1 = empty.flip_scope(s1);
        assert!(with_s1.contains(&s1));

        // Flip removes when present
        let back_to_empty = with_s1.flip_scope(s1);
        assert!(!back_to_empty.contains(&s1));

        // Flip twice returns to original
        let set = ScopeSet::from_iter([s1, s2]);
        let flipped_once = set.flip_scope(s1);
        let flipped_twice = flipped_once.flip_scope(s1);
        assert_eq!(set, flipped_twice);
    }

    #[test]
    fn test_flip_scope_macro_hygiene() {
        // Simulate Racket's macro expansion hygiene:
        // 1. Create macro scope
        // 2. Flip on input (adds scope to use-site identifiers)
        // 3. After expansion, flip on output
        //    - Use-site: scope gets removed (was added, then flipped off)
        //    - Introduced: scope gets added (wasn't there, then flipped on)

        let macro_scope = ScopeId(100);

        // Use-site identifier (from macro call input)
        let use_site = ScopeSet::from_iter([ScopeId(1), ScopeId(2)]);

        // Step 1: Flip on input (adds macro_scope)
        let use_site_after_input_flip = use_site.flip_scope(macro_scope);
        assert!(use_site_after_input_flip.contains(&macro_scope));

        // Step 2: After expansion, flip on output (removes macro_scope)
        let use_site_final = use_site_after_input_flip.flip_scope(macro_scope);
        assert!(!use_site_final.contains(&macro_scope));
        assert_eq!(use_site, use_site_final); // Back to original!

        // Introduced identifier (from macro template, no macro_scope initially)
        let introduced = ScopeSet::from_iter([ScopeId(1)]);
        assert!(!introduced.contains(&macro_scope));

        // Introduced identifiers don't go through input flip, only output flip
        // Step 2: Flip on output (adds macro_scope)
        let introduced_final = introduced.flip_scope(macro_scope);
        assert!(introduced_final.contains(&macro_scope));

        // Now use_site_final and introduced_final have different scopes
        // use_site_final: {S1, S2} (no macro_scope)
        // introduced_final: {S1, S100} (has macro_scope)
        assert!(!use_site_final.contains(&macro_scope));
        assert!(introduced_final.contains(&macro_scope));
    }

    #[test]
    fn test_sorted_invariant() {
        // Test that scopes are always kept sorted
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);
        let s3 = ScopeId(3);

        // From iterator (potentially unsorted input)
        let set = ScopeSet::from_iter([s3, s1, s2]);
        let vec = set.to_sorted_vec();
        assert_eq!(vec, vec![s1, s2, s3]);

        // Adding in non-sorted order
        let set2 = ScopeSet::new().with_scope(s3).with_scope(s1).with_scope(s2);
        let vec2 = set2.to_sorted_vec();
        assert_eq!(vec2, vec![s1, s2, s3]);
    }

    #[test]
    fn test_with_scope_idempotent() {
        let s1 = ScopeId(1);
        let set = ScopeSet::singleton(s1);

        // Adding same scope again should be idempotent
        let set2 = set.with_scope(s1);
        assert_eq!(set, set2);
        assert_eq!(set2.len(), 1);
    }

    #[test]
    fn test_from_hashset() {
        let mut hs = HashSet::new();
        hs.insert(ScopeId(3));
        hs.insert(ScopeId(1));
        hs.insert(ScopeId(2));

        let ss = ScopeSet::from(hs);
        assert_eq!(ss.len(), 3);
        assert_eq!(ss.to_sorted_vec(), vec![ScopeId(1), ScopeId(2), ScopeId(3)]);
    }
}
