//! What a host sets of an interpreter's memory before it is built (#907,
//! `PRD/GC_PRD.md` §14): the main stack's cap, the heap's limit (5e.7,
//! #1057) and the collector's policy (5a.3, #1053), to which 5g adds a
//! shared budget. Core re-exports it at its old paths, `patina_core::HeapConfig`
//! and `patina_core::heap::config`, which it was promised at (#907).
//!
//! A [`HeapConfig`] is taken at construction, by reference, and is not kept:
//! the limits it names size or reserve memory, so there is no later moment
//! at which setting one could mean the same thing. Its fields are private
//! and it is built by methods, so a later stage adds a setting without
//! breaking a host that builds one today.
//!
//! Precedence, for each limit: what the configuration says, held to the
//! machine's memory budget ([`MemoryLimits::stack_cap_for`],
//! [`MemoryLimits::heap_limit_for`], #929); where it says nothing, the
//! default fitted to the machine ([`MemoryLimits::default_stack_cap`],
//! [`MemoryLimits::default_heap_limit`]). The environment is read only by
//! [`HeapConfig::from_env`], which the constructors that take no
//! configuration use: a host that passes its own configuration gets what it
//! wrote, held to the memory budget, whatever the process's environment
//! holds.

use crate::budget::MemoryLimits;

/// The variable [`HeapConfig::from_env`] reads the main stack's cap from,
/// in the grammar of [`parse_size`]. `--stack-max` is the same setting on
/// the command line, and wins over it.
pub const STACK_MAX_VAR: &str = "PATINA_STACK_MAX";

/// The variable [`HeapConfig::from_env`] reads the heap's limit from, in
/// the same grammar. `--heap-max` is the same setting on the command line,
/// and wins over it.
pub const HEAP_MAX_VAR: &str = "PATINA_HEAP_MAX";

/// The variable [`HeapConfig::from_env`] reads whether a heap is generational
/// from: `1`, or `0`, empty or unset for not. A switch for measuring GC stage
/// 7 (#1492), not an interface.
#[doc(hidden)]
pub const GENERATIONAL_VAR: &str = "PATINA_GC_GENERATIONAL";

/// An interpreter's memory settings (the module comment says how one is
/// used). `HeapConfig::new()` is the default configuration: every setting
/// left to its default, and nothing read from the environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeapConfig {
    max_stack: Option<u64>,
    max_heap: Option<u64>,
    max_code: Option<u64>,
    policy: HeapPolicy,
}

/// A heap's collection policy (`PRD/GC_PRD.md` §9): whether its collector
/// runs sticky generations and whether it evacuates. Fixed for the heap's
/// life (§2 decision 25), because code compiled for one heap
/// compiles its barrier kind in (§10). Both are `false` until a measured
/// gate turns one on: generations at stage 7 ([K1]), evacuation at stage 8;
/// a heap built under the tree-walker stays `{false, false}` for good
/// (§11.4).
///
/// Hidden, so its shape can still change without a host noticing (#1053,
/// 5a.3). Since stage 7a (#1492) `generational` has the heap run the write
/// barrier, and nothing more yet: every collection is still a major.
///
/// [K1]: https://github.com/avalonalex/patina/blob/main/PRD/GC_PRD.md#k1
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeapPolicy {
    /// Sticky-mark generations: minors between majors (§9.2).
    pub generational: bool,
    /// Evacuation of fragmented blocks (§9.4).
    pub evacuation: bool,
}

impl HeapConfig {
    /// The default configuration: nothing set, nothing read from the
    /// environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// The configuration the environment asks for: [`STACK_MAX_VAR`] and
    /// [`HEAP_MAX_VAR`] where each is set and not empty, and the defaults
    /// otherwise. What the
    /// constructors that take no configuration use.
    ///
    /// # Panics
    ///
    /// Where a variable is set to something that is not a size
    /// ([`parse_size`]): a limit quietly ignored is a limit not held. A
    /// program that would rather report it calls
    /// [`HeapConfig::try_from_env`].
    pub fn from_env() -> Self {
        match Self::try_from_env() {
            Ok(config) => config,
            Err(error) => panic!(
                "{}: {error}",
                error.variable().unwrap_or("a memory setting")
            ),
        }
    }

    /// [`HeapConfig::from_env`], answering a malformed variable as an error
    /// where that panics; [`SizeError::variable`] names it.
    pub fn try_from_env() -> Result<Self, SizeError> {
        let read = |variable: &'static str| {
            let text = std::env::var_os(variable).filter(|text| !text.is_empty());
            text.map(|text| {
                parse_size(&text.to_string_lossy()).map_err(|error| SizeError {
                    variable: Some(variable),
                    ..error
                })
            })
            .transpose()
        };
        let generational = match std::env::var(GENERATIONAL_VAR).as_deref() {
            Ok("1") => true,
            Ok("" | "0") | Err(std::env::VarError::NotPresent) => false,
            other => panic!("{GENERATIONAL_VAR}: {other:?}, where the values are `1` and `0`"),
        };
        Ok(Self {
            policy: HeapPolicy {
                generational,
                ..HeapPolicy::default()
            },
            max_stack: read(STACK_MAX_VAR)?,
            max_heap: read(HEAP_MAX_VAR)?,
            ..Self::new()
        })
    }

    /// Set the main stack's cap, in bytes: the most the VM's frames and
    /// registers may take before a call raises `&stack-exhausted`. A value
    /// under [`STACK_CAP_FLOOR`](crate::budget::STACK_CAP_FLOOR) (2 MiB) is
    /// raised to it, since the last MiB of the cap is the room a handler
    /// for the condition runs in. A value above the memory budget, physical
    /// memory or the cgroup's limit, is held to it (#929):
    /// [`HeapConfig::stack_cap`] answers what a machine built from this
    /// configuration holds. The tree-walker keeps no cap and ignores the
    /// setting.
    pub fn max_stack(&mut self, bytes: u64) -> &mut Self {
        self.max_stack = Some(bytes);
        self
    }

    /// Set the most bytes of machine code that the VM keeps, in blocks of 64
    /// KiB: 0 has it compile nothing, and run every procedure in its
    /// interpreter. Only a build with the VM's feature `jit` compiles (#1441),
    /// and the setting may change until that is the default. The heap's limit
    /// holds the code to a 16th of itself besides.
    pub fn max_code(&mut self, bytes: u64) -> &mut Self {
        self.max_code = Some(bytes);
        self
    }

    /// What [`HeapConfig::max_code`] set, or 8 MiB.
    pub fn code_cap(&self) -> u64 {
        self.max_code.unwrap_or(8 << 20)
    }

    /// The main stack's cap under this configuration, in bytes: what
    /// [`HeapConfig::max_stack`] set, raised to the floor and held to the
    /// memory budget ([`MemoryLimits::stack_cap_for`], #929), or the
    /// default fitted to the machine's memory, its cgroup's limit and
    /// `RLIMIT_AS` ([`MemoryLimits::default_stack_cap`]). The limits are
    /// read at this call.
    pub fn stack_cap(&self) -> u64 {
        let limits = MemoryLimits::detect();
        match self.max_stack {
            Some(bytes) => limits.stack_cap_for(bytes),
            None => limits.default_stack_cap(),
        }
    }

    /// Set the heap's limit, in bytes: the most the heap may hold, its
    /// objects' memory, their metadata, and what is held outside it for them
    /// (`(gc-stats)`'s `committed-bytes`, `metadata-bytes` and
    /// `external-bytes`; the owner's rulings of 2026-12-25, Q2 and Q6 on
    /// #1057). Where a heap cannot stay within it, the program is raised
    /// `&heap-exhausted`, which it can catch (5e.9); one that uses up the
    /// reserve kept for a handler stops the process, with a message that
    /// names the limit (`docs/GC_DESIGN.md` §6.5).
    ///
    /// A value under [`HEAP_LIMIT_FLOOR`](crate::budget::HEAP_LIMIT_FLOOR)
    /// (16 MiB) is raised to it, and one above the memory budget, physical
    /// memory or the cgroup's limit, is held to it.
    /// [`HeapConfig::heap_limit`] answers what that makes of it. The limit
    /// is not the process's: the VM's stack has a cap of its own
    /// ([`HeapConfig::max_stack`]), and the tree-walker's pending calls are
    /// counted by nothing.
    pub fn max_heap(&mut self, bytes: u64) -> &mut Self {
        self.max_heap = Some(bytes);
        self
    }

    /// The heap's limit under this configuration, in bytes: what
    /// [`HeapConfig::max_heap`] set, raised to the floor and held to the
    /// memory budget ([`MemoryLimits::heap_limit_for`]), or the default, 4
    /// GiB or three quarters of the budget
    /// ([`MemoryLimits::default_heap_limit`]). The limits are read at this
    /// call. A heap whose reservation the system would not grant whole, as
    /// under a small `RLIMIT_AS`, holds what it was granted, and
    /// `(gc-stats)`'s `heap-limit` says so.
    pub fn heap_limit(&self) -> u64 {
        self.heap_limit_in(&MemoryLimits::detect())
    }

    /// [`HeapConfig::heap_limit`] on a machine of `limits`: a heap's own
    /// reading, which has them, and the tests'.
    #[doc(hidden)]
    pub fn heap_limit_in(&self, limits: &MemoryLimits) -> u64 {
        match self.max_heap {
            Some(bytes) => limits.heap_limit_for(bytes),
            None => limits.default_heap_limit(),
        }
    }

    /// The size a heap of this configuration asks for its reservation, on a
    /// machine of `limits`: what holds the limit that was set
    /// ([`MemoryLimits::heap_reservation_for`]), or the default's
    /// ([`MemoryLimits::heap_reservation_bytes`]), at most a quarter of an
    /// `RLIMIT_AS` that nobody asked the heap to pass.
    #[doc(hidden)]
    pub fn heap_reservation_in(&self, limits: &MemoryLimits) -> u64 {
        match self.max_heap {
            Some(_) => limits.heap_reservation_for(self.heap_limit_in(limits)),
            None => limits.heap_reservation_bytes(),
        }
    }

    /// The collection policy a heap built from this configuration runs
    /// ([`HeapPolicy`]): `{false, false}` unless [`Self::generational`] was
    /// asked.
    #[doc(hidden)]
    pub fn policy(&self) -> HeapPolicy {
        self.policy
    }

    /// Have the heap be generational, or not ([`HeapPolicy`]). The
    /// tree-walker's heaps are not, whatever is asked (§11.4).
    #[doc(hidden)]
    pub fn generational(&mut self, on: bool) -> &mut Self {
        self.policy.generational = on;
        self
    }
}

/// Why a text is not a size ([`parse_size`]): the text, and what is wrong
/// with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeError {
    text: String,
    reason: &'static str,
    variable: Option<&'static str>,
}

impl SizeError {
    /// The environment variable that held the text, where
    /// [`HeapConfig::try_from_env`] read it: [`STACK_MAX_VAR`] or
    /// [`HEAP_MAX_VAR`]. The message does not name it.
    pub fn variable(&self) -> Option<&'static str> {
        self.variable
    }
}

impl std::fmt::Display for SizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`{}` is not a size ({}): a size is a number of bytes, or a number followed by K, M or G \
             for binary kilobytes, megabytes or gigabytes, as 64M is",
            self.text, self.reason
        )
    }
}

impl std::error::Error for SizeError {}

/// A size in bytes from its text, the grammar `--stack-max`, `--heap-max`
/// and their variables share: decimal digits, then optionally one of `K`, `M`
/// or `G` in either case, binary (1024, 1024², 1024³), as `java -Xss` and
/// GHC's `-K` read theirs. Nothing else: no sign, no fraction, no space, no
/// `B`.
pub fn parse_size(text: &str) -> Result<u64, SizeError> {
    let error = |reason| SizeError {
        text: text.to_string(),
        reason,
        variable: None,
    };
    let (digits, shift) = match text.as_bytes().last() {
        Some(b'K' | b'k') => (&text[..text.len() - 1], 10),
        Some(b'M' | b'm') => (&text[..text.len() - 1], 20),
        Some(b'G' | b'g') => (&text[..text.len() - 1], 30),
        _ => (text, 0),
    };
    if digits.is_empty() {
        return Err(error("no number"));
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(error("not a whole number"));
    }
    let number: u64 = digits.parse().map_err(|_| error("too large"))?;
    number
        .checked_mul(1 << shift)
        .ok_or_else(|| error("too large"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_bytes_with_a_binary_suffix() {
        assert_eq!(parse_size("0"), Ok(0));
        assert_eq!(parse_size("4096"), Ok(4096));
        assert_eq!(parse_size("2K"), Ok(2 << 10));
        assert_eq!(parse_size("2k"), Ok(2 << 10));
        assert_eq!(parse_size("64M"), Ok(64 << 20));
        assert_eq!(parse_size("64m"), Ok(64 << 20));
        assert_eq!(parse_size("8G"), Ok(8 << 30));
        assert_eq!(parse_size("8g"), Ok(8 << 30));
        assert_eq!(parse_size("17179869183G"), Ok(17_179_869_183 << 30));
    }

    #[test]
    fn what_is_not_a_size_says_why() {
        for (text, reason) in [
            ("", "no number"),
            ("M", "no number"),
            ("-1", "not a whole number"),
            ("+1", "not a whole number"),
            ("1.5G", "not a whole number"),
            ("1 M", "not a whole number"),
            ("1MB", "not a whole number"),
            ("1MiB", "not a whole number"),
            ("0x10", "not a whole number"),
            ("١٢", "not a whole number"),
            ("18446744073709551616", "too large"),
            ("17179869184G", "too large"),
        ] {
            let error = parse_size(text).expect_err(text);
            assert_eq!(error.reason, reason, "{text}");
            assert!(error.to_string().contains(&format!("`{text}`")), "{error}");
        }
    }

    /// A configuration's cap is what it was given, never under the floor;
    /// one that was given none answers the machine's default, which is
    /// between the floor and the ceiling whatever the machine.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "Miri has no sysctlbyname, and reads no files under isolation"
    )]
    fn the_cap_is_what_was_set_or_the_default() {
        use crate::budget::{STACK_CAP_CEILING, STACK_CAP_FLOOR};
        assert_eq!(HeapConfig::new().max_stack(64 << 20).stack_cap(), 64 << 20);
        assert_eq!(HeapConfig::new().max_stack(1).stack_cap(), STACK_CAP_FLOOR);
        assert_eq!(HeapConfig::new().max_stack(0).stack_cap(), STACK_CAP_FLOOR);
        // More than the default's ceiling may be asked for, and is held to
        // the machine's memory budget where that is known (#929).
        let budget = MemoryLimits::detect().budget();
        assert_eq!(
            HeapConfig::new().max_stack(u64::MAX).stack_cap(),
            budget.unwrap_or(u64::MAX).max(STACK_CAP_FLOOR),
        );
        if let Some(budget) = budget.filter(|&budget| budget > STACK_CAP_CEILING) {
            assert_eq!(
                HeapConfig::new().max_stack(budget - 4096).stack_cap(),
                budget - 4096,
                "a cap above the default's ceiling and under the budget is held as asked"
            );
        }
        let default = HeapConfig::new().stack_cap();
        assert_eq!(default, MemoryLimits::detect().default_stack_cap());
        assert!((STACK_CAP_FLOOR..=STACK_CAP_CEILING).contains(&default));
        // A later setting replaces an earlier one, and a clone is its own.
        let mut config = HeapConfig::new();
        config.max_stack(4 << 20).max_stack(8 << 20);
        let copy = config.clone();
        config.max_stack(16 << 20);
        assert_eq!((copy.stack_cap(), config.stack_cap()), (8 << 20, 16 << 20));
    }

    /// The heap's limit is what was set, held to the floor and to memory,
    /// or the default, and is no part of the stack's cap.
    #[test]
    fn the_heap_s_limit_is_what_was_set_or_the_default() {
        const GIB: u64 = 1 << 30;
        let machine = MemoryLimits {
            physical: Some(8 * GIB),
            ..MemoryLimits::default()
        };
        let mut config = HeapConfig::new();
        assert_eq!(config.heap_limit_in(&machine), 4 * GIB);
        config.max_stack(GIB);
        assert_eq!(config.heap_limit_in(&machine), 4 * GIB);
        config.max_heap(GIB).max_heap(5 * GIB);
        assert_eq!(config.heap_limit_in(&machine), 5 * GIB);
        config.max_heap(9 * GIB);
        assert_eq!(config.heap_limit_in(&machine), 8 * GIB);
        config.max_heap(0);
        assert_eq!(config.heap_limit_in(&machine), 16 << 20);
        assert_eq!(config.max_stack, Some(GIB));
    }

    /// The default limit takes no more than a quarter of an address-space
    /// limit, though it is above that; one that was set asks for all it
    /// needs.
    #[test]
    fn only_a_limit_that_was_set_passes_a_quarter_of_the_address_space() {
        const GIB: u64 = 1 << 30;
        let machine = MemoryLimits {
            physical: Some(64 * GIB),
            address_space: Some(4 * GIB),
            ..MemoryLimits::default()
        };
        let mut config = HeapConfig::new();
        assert_eq!(config.heap_limit_in(&machine), 4 * GIB);
        assert_eq!(config.heap_reservation_in(&machine), GIB);
        config.max_heap(GIB / 2);
        assert_eq!(config.heap_reservation_in(&machine), GIB);
        config.max_heap(2 * GIB);
        assert!(config.heap_reservation_in(&machine) > 2 * GIB);
    }

    /// Every configuration's policy is whole-heap and non-moving until a
    /// measured gate changes the default (§9): built by `new`, given a
    /// stack cap, or read from the environment.
    #[test]
    fn the_policy_is_whole_heap_and_non_moving() {
        let off = HeapPolicy {
            generational: false,
            evacuation: false,
        };
        assert_eq!(HeapPolicy::default(), off);
        assert_eq!(HeapConfig::new().policy(), off);
        assert_eq!(HeapConfig::new().max_stack(64 << 20).policy(), off);
        assert_eq!(HeapConfig::try_from_env().unwrap().policy(), off);
    }
}
