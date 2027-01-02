# Garbage Collection Design

**Status:** Describes the collector as built today. It was first built in PRs
#4–#11 (merged 2026-07-31 to 2026-08-03), with the weak continuation
tables of 2026-08-05 (#19), which stage 4e.5 replaced with continuations as
heap objects (#945). The redesign that replaces it is designed and
planned in [`PRD/GC_PRD.md`](../PRD/GC_PRD.md); this file is rewritten as
that plan's stages land. Stage numbers here are the redesign's
(`PRD/GC_PRD.md` §19).
**Date:** first written 2026-07-31. §1, §2 and §12 are that design record,
kept as history. The rest is the collector as built, rewritten as each stage
lands, last at the end of stage 5 (2026-12-26, #1052).
**Supersedes:** `PRD/ARCHIVE/phase1_optimization_2026_02/GC_DESIGN.md` (pre-TaggedValue, proposed `rust-gc` over the deleted `Value` enum)
**Extends:** `PRD/TRACK_P_PERFORMANCE_PRD.md` §P6 (VM-only mark-and-sweep sketch)

---

## 1. Problem Statement

*History: the problem as it stood on 2026-07-31, before anything was
collected. Both backends have collected since 2026-08-03 (#11); §3.0 has the
heap as built.*

Neither backend reclaims heap memory. The `Heap` has per-arena free lists that
every `alloc_*` drains, but **nothing ever pushes to them** — long-running
programs grow the arenas monotonically. Additionally, R7RS allows cyclic
structures (`set-cdr!`, closures capturing their own environment), which the
`Rc`-based ownership of environments and heap payloads can never reclaim even
after the whole cluster becomes unreachable.

Goals:

1. Both backends collect garbage — the tree-walker favoring simplicity and
   obvious correctness, the VM with headroom for future performance work.
2. Cycles are reclaimed, including closure ↔ environment cycles.
3. The collector is pluggable: the algorithm can be swapped (e.g. generational
   for the VM later) without touching backend root enumeration, and vice versa.
4. The default build is unaffected until the GC is proven (Cargo feature flag).

Non-goals (v1):

- **Moving/compacting collection.** Ruled out by the current architecture — see §3.4.
- **GC-managing environments.** They stay `Rc`; the collector traces *through*
  them. §8 explains why cycles are still fully reclaimed.
- **Concurrent or incremental collection.** Stop-the-world only.
- **Weak symbol interning.** Symbols were immortal in v1; their table is weak
  since 5c.6 (§9.2).

---

## 2. Key Decisions (summary)

*History: the decisions of 2026-07-31, row 8 updated at 4e.5. Where the
redesign (`PRD/GC_PRD.md`) has moved a decision since, §4 and the sections
it points to have it as built: since 5a the contract traits are
`patina-gc`'s and marking runs on its `MarkRegion`.*

| # | Decision | Rationale |
|---|----------|-----------|
| 1 | Non-moving stop-the-world mark-and-sweep | Indices escape `TaggedValue` (§3.4); free lists + in-place slot reuse already exist |
| 2 | **One collector implementation shared by both backends** | Same `SharedHeap`, same object graph; backends differ only in roots + safe points |
| 3 | Pluggability = `Collector` trait (algorithm) × `RootProvider` trait (root providers) | The seam between "how to collect" and "what is live" is the stable boundary |
| 4 | Mark state = side bit-vectors per arena, owned by the visitor per collection | No `TaggedValue` bloat, no object header changes, no idle state on `Heap` |
| 5 | Sweep pushes to the existing free lists **and tombstones the slot** | Allocation path unchanged; tombstoning drops `Rc` payloads eagerly, and a host payload drops in the same collection's drain (§4.6) → breaks env cycles (§8) |
| 6 | Safe point = top of each backend's driver loop, guarded by a re-entrancy defer counter | All Rust-stack temporaries are dead or restored there (§7) |
| 7 | Environments traced via new `Environment::for_each_value`, deduped by `Rc` pointer | Globals/bindings live in Rust `HashMap`s outside the arenas |
| 8 | VM continuations are heap objects of words since 4e.5 (#945), in the collector's blocks since 5d.6 (#1056): the marker traces each from whatever holds it, as a vector, and the account charges its bytes as heap bytes at its allocation | Until then the payloads lived in side tables on `VmState`, traced by its root provider **weakly** (2026-08-05, #19, to 4e.5): payloads traced only for marked `VmContinuationRef { id, bytes }` handles, dead entries pruned — heap-only tracing under-approximated, strong table tracing over-approximated into a monotonic leak (§9.5) |
| 9 | Runtime mode gate (no Cargo feature); off by default until 2026-08-03 (#11), adaptive-on since | Baseline behavior stayed bit-identical through differential testing at every stage; the CI lanes enforce it permanently |

---

## 3. Ground Truth: Current Memory Architecture

*As built, after stage 5 (2026-12-26). The architecture of 2026-07-31 that
the collector was designed against, four typed arenas of indices, went with
the last of them at 5e.1 (#1057); what it was is in this file's history.*

### 3.0 The heap as built (2026-12-26, after stage 5)

`Heap` (`crates/patina-core/src/heap/mod.rs`, `pub struct Heap`) keeps every
object in the spaces of its collector, `region`, below: an object is a run of
granules at an address, and its word is that address with a tag (§3.2). There
is no arena since 5e.1 (#1057), which deleted the last one, empty of
production objects since 5d.6 (#1056), with its free list, its stamps and its
sweep; pairs left theirs at 5b.5 (#1054), and the other kinds in stages 5c
and 5d. The one `Vec` the heap keeps is the table of primitives, which the
binary and its hosts bound, and the test `the_heap_holds_no_arena`
(`reentry_lint_control.rs`) refuses another. `Heap::alloc_pair` allocates a
granule from the heap's carrier's buffer (`heap/block_pairs.rs`), and the
blocks are swept lazily, by the allocator (§4.5).

- Beside the spaces the heap keeps:
  - the intern table (`intern_table`, §9.2), the scope-set table (`scope_sets`, §9.9), the syntax objects'
    two tables (`syntax`, §9.11), the document tables (`documents`), the core-syntax markers (`core_syntax_table`) and the
    primitives, each behind a `HeapTable` since 5e.2 (#1057, §4.1);
  - the byte account and the trigger (`account`, `gc_threshold`, §6) and
    the telemetry (§6.2);
  - the carrier (`mutator`, a pinned `Rc` the machines share, §7);
  - the instance (`instance`: the features, the file system and the
    current ports);
  - the handle table (`handles`), which holds what more than one owner
    reaches outside the heap's borrow, each behind a `HeapTable`
    (`heap/table.rs`): the handles, the root set, the `PortTable`, the
    `FinalRegistry`'s lists, the `HostPayloadTable`, the placeholder list
    and the `CodeStore`.
- Last, `region`: the heap's `MarkRegion<CoreModel>` over its reservation
  of address space (`reservation_range`, §6.4). It drives every collection
  since 5a.12c (`heap/major.rs`, §4), and its blocks are allocated for the
  heap's carrier, which is bound to it when the heap is made
  (`Carrier::new_bound`) and lent to each major in its `MutatorSet`.
  `heap/layouts.rs` declares each kind, and the module its layout's comment
  names allocates and reads it. By space:
  - the **small-object space** holds the pair, the closure, the parameter,
    the tree-walker's closure and continuation and the environment
    specifier, a captured variable's cell, a promise and its box, a prompt
    tag, a label placeholder, a flonum, a complex number, an ephemeron, an
    error object, an identifier, a port, a macro, and a vector, a string or
    a bytevector of at most 8 KiB: 1,023 elements, 2,046 characters, 8,184
    bytes;
  - the **large-object space** holds one over that (5d.2 to 5d.6, #1056);
  - the **non-moving space** holds the code descriptor, the symbol, the
    global cell, the binding record and the record type;
  - the **immortal space** holds the primitive and the syntactic keyword's
    marker, which the binary and its hosts bound.

### 3.1 The heap's handle

`SharedHeap`, a handle of its own type over `Rc<HeapCell>`
(`heap/mod.rs`; an alias of `Rc<RefCell<Heap>>` until 5a.0.6, #1053), whose
cell was a `RefCell<Heap>` until 5e.2 (#1057; `heap/cell.rs`, §4.1). One heap instance is shared by
the parser, macro expander, environments, and both backends. Primitives take
short-lived `borrow()` guards constantly, for a read, a store and an
allocation alike since 5e.2 (#1057) — any GC entry point must hold no
outstanding borrow, since a collection takes the heap whole and panics on one.

### 3.2 Value encoding

`TaggedValue` (`crates/patina-core/src/tagged_value.rs`) is a 64-bit word:
a tag in its low bits (the table below) and a payload over it. An immediate
is its own value, as is a flonum of most magnitudes since 5f (#1058; §3.0
says which have a box), and a heap reference is the address of its object. In a check build (debug, or release with
`patina-core`'s `gc-check` feature; #621) bits 48–63 of a reference also
carry the generation of the object's granule. Every copy of a value carries
the same stamp, so `eq?` and the other raw-bit consumers see one key per
object, and a reference to a granule handed out again is refused where it is
used, instead of reading the new tenant. Until 5e.1 (#1057) a reference was
an index into a typed arena.

**A pair is an address** since 5b.5 (#1054), which deleted the pair arena:
a pair in a granule of the heap's small-object space is its 16-aligned
address with the tag `0100`, and in a check build its granule's stamp in
bits 48–63 (5b.1 PR 3, §11 item 13). Only `Heap::alloc_pair` makes one, for
the heap's carrier, writing the car and cdr as initializing stores. The
accessors (`heap/block_pairs.rs`), built beside the arena's at 5b.2 as twins
(the owner's ruling of 2026-12-18 on #1054) and renamed at the move, reach
the two words as `HeapSlot`s through `Regions::granule_slots_of`, which refuses
in every build, with one check for both words, an address that is not a
granule of the reservation's data: the release range check at
the trust boundary (`PRD/GC_PRD.md` §11.3). A check build also refuses a
stale stamp, the block side of #621's slot checks, and a `GC_POISON` word.
The pair
accessors need the collector in the heap: while a collection has it out
(`Heap::take_region`) nothing reads or allocates a pair.

**A VM closure is an address** since 5c.4 (#1055), which deleted its
arena variant: its 16-aligned address in the small-object space with the
tag `0101`, and in a check build its granule's stamp, as a pair's. Only
`Heap::alloc_vm_closure` and `alloc_vm_closure_unchecked` (the VM's
`MakeClosure`) make one, writing its descriptor, its free variables and
its padding as initializing stores (`heap/block_closures.rs`). Its length
is its descriptor's count (§3's "A length in the referent"), which the
allocation asserts in every build. The accessors check the same things a
pair's do: in every build that the address is in the data, and that a free
variable read in place is below its descriptor's count; in a check build a
stale stamp and a `GC_POISON` word.

**A primitive and a parameter are addresses under `1111`** since 5c.5
(#1055; `heap/block_objects.rs`): a header, whose type code says the kind,
then fixed words. They are the first of the small headered kinds, and
5c.10's, below, follow their form. §6 first laid the procedure kinds out on `0101` with a
descriptor's reference first; they keep a header under `1111` (engineering
call E5 on #1055), since under `0101` every call
through a closure would first have to tell a closure's descriptor from a
parameter's. That is final since 5f.3 (#1058), a continuation's header too: a
wrapper that made invoking one an ordinary call was measured to save the call
nothing. An accessor (`Heap::headered`) checks, in every build, that the
word's granule is in the data, once for the header and the word after it,
and answers a kind's object only where the header's type code is the
kind's; a check build also refuses a stale stamp and a `GC_POISON` word.

- **A primitive** is 16 B in the immortal space: its header and the index of
  its `Procedure` in a table the heap keeps for its life
  (`Heap::primitives`). No major marks, traces, sweeps or frees one: the
  marker answers its word as live from its block's space
  (`Marker::met`), and a marking counts the immortal objects
  live from its start (`MarkBits::blocks`). `eq?` compares words, and each
  `Heap::alloc_procedure` makes a new one, whatever `Rc` it is handed, so
  the check build's assertion that no two shared one (#1025) went.
- **So a running program must not make one again and again.** The immortal
  space holds what the binary, its hosts and the libraries bound (M1). Three
  things made a fresh primitive each time, which the sweep used to give
  back: a form with a quasiquote, whose constructors the compiler supplies
  on either backend; an abort to a prompt with no handler; and the R5RS
  environment procedures, each call defining their names in the namespace
  it builds. Each now shares one a name (`Heap::shared_primitive`, which
  `Cx::define_primitive` takes too), and `immortal_primitives.rs` holds
  both backends to it. `Heap::alloc_procedure` is for a library as it is
  built and a host's registration.
- **A parameter** is 32 B in the small-object space, in the pairs' lane,
  since a program keeps its parameters: its value, then its converter, whose
  absence a bit of the header's payload says. The layout is transitional
  (§6): stage 9 puts a cell in the value's place.
- **A tree-walker closure, a captured continuation and an environment
  specifier** are 16 B in the small-object space: a header and the id of an
  entry in the host payload table (§4.6), which holds what the kind is in
  Rust. A bit of a specifier's header says whether it is mutable (§6 gives
  it a third word for that, and 32 B). A continuation held the bytes of its
  payload too, for the account; they are measured again from the payload
  where a major traces it, since nothing changes a capture's stacks.
  Closures and captures go to the apart lane, as the VM's closures do.
- **A symbol** (5c.6; `heap/symbols.rs`) is a header, its name's hash (§3.2's
  "The identity hash") and its name in UTF-8, whose length in bytes is the
  header's payload: 32 B for a name of up to 16 bytes. It is allocated in
  the non-moving space, since most symbols live as long as the program. A
  name over `INLINE_MAX` bytes, what is left of the space's 8 KiB, is an
  `Rc<str>` in the host payload table (E8 on #1055), and its symbol is of a
  second kind, `LongSymbol`: the header, the hash and the entry's id. A
  symbol the intern table does not hold (a relinked spelling's, a prompt
  tag's name) is of a third, `LoneSymbol`, laid out as the first, or has a
  bit of its header set where its name is long, so that a marking tells an
  interned key by its header (§9.2). No word of any changes once the symbol is made, so a name is lent for as
  long as the heap is borrowed (`Heap::get_symbol_name`).
- **A global cell and a binding record** (5c.8; `heap/block_records.rs`,
  §4.7) are 32 B each in the non-moving space, and neither is ever a
  value. Their accessors differ from the other kinds': a release build
  checks the address and reads no header, since a linked global reads one
  of each.
- **The kinds of a word or two** (5c.10; `heap/block_boxes.rs`), in the
  small-object space but for the last. A captured variable's **cell**, 16 B,
  goes to the apart lane beside the closures that captured the variable. A
  **promise**, 16 B, names its **box**, 32 B: a fixnum that says whether the
  promise is forced, and its thunk or value. Both go to the pairs' lane, since a
  stream's promises are its pairs' cdrs, as do a **prompt tag**, 32 B, its
  number and its name's symbol, and the reader's **label placeholder**, 16 B,
  whose label is a raw word where §6 has a fixnum, since the lexer accepts
  any `usize`. A **syntactic keyword's marker**, 16 B, is in the immortal
  space and holds its form's place in `ALL_CORE_FORMS`: there is one a form
  and heap, so the binary bounds them (M1).
- **Flonums and complex numbers** (5c.10; `heap/block_numbers.rs`), in the
  small-object space's apart lane, since most are a computation's, dead before
  the next major. A **flonum**, 16 B, is a header and its `f64`, a raw word
  that no walk reads and that may hold any bits, `GC_POISON`'s among them; a
  **complex number**, 32 B, its two parts, each a real number.
  `Heap::number` is the one read of a number that is no fixnum. Arithmetic on two flonums reads each
  once (`two_flonums` in `heap/numeric.rs`): the general path asks an
  operand's kind about ten times an operation, and with a flonum in the blocks
  that cost float code 7.7% more instructions on the VM, where the direct path
  takes 29% fewer than the arena did (2026-12-22; `fibfp` and a Mandelbrot
  loop).
  A flonum has a second form, **a word with no box**, since 5f.4 (#1058;
  PRD §5), for a magnitude from 2⁻²⁵⁵ up to 2²⁵⁷:
  `TaggedValue::immediate_flonum` takes a bias from the double's bits and
  rotates them by four, so that the low three are `010` or `011` and the
  double comes back whole. Every reader takes both forms: `Heap::get_real`,
  `is_real` and `number`, on which arithmetic, `eqv?`, `equal?`, its hash and
  the printers rest. `Heap::alloc_real` answers that word in the band since
  5f.5, for ±0.0, ±∞ and `f64::NAN` the heap's one box of each, immortal and
  made on first use, and for any other a box of its own. So two flonums that
  are `eqv?` are `eq?` too, but those of a box of their own (1e300, a
  subnormal): an `eq?` hash table finds one by the other, and an ephemeron
  keyed by one never breaks. `eqv?` and `equal?` answer as before. chibi and
  Gauche differ on `eq?`, which R7RS leaves open; the suite's
  `data/flonum-identity.scm` and its rows in `DIVERGENCES.tsv` say where.
- **Bignums and ratnums** (5d.4, #1056; `heap/block_bignums.rs`), in the same
  lane and for the same reason, a bignum over 8 KiB, 1,023 limbs, in the
  large-object space. A **bignum** is `header(len), limb₀…`, `8 + 8n` bytes
  rounded up: its magnitude's 64-bit limbs, least first, inline (the owner's
  ruling D1b (a) on #1056), its sign its type code. A **ratnum**, 32 B, is its
  numerator and denominator, each a fixnum or a bignum, in lowest terms.
  Neither is written after it is made. The arithmetic is still `num-bigint`'s:
  an operation copies its operands' limbs out and its answer's in
  (`Limbs::to_bigint`, `Heap::alloc_bigint`), and no value of that crate is in
  the heap. What takes no longer than such a copy reads the limbs where they
  are: `=`, `eqv?`, the order of two integers, the tests for zero, and a sum,
  a difference, a negation and a product by one limb (`Heap::integer_sum`,
  `Heap::integer_product_by_a_limb`), which through `num-bigint` took 2.5
  times as long from 500 limbs on.
- **Records** (5d.5, #1056; `heap/block_record_instances.rs`), in the
  small-object space's pairs' lane, over 8 KiB, 1,023 fields, in the
  large-object space: `record-type reference, f₀…`, `8 + 8n` bytes rounded
  up, with no header. A record has as many fields as its type's `nfields`
  counts, a fixnum the collector reads to size it ("A length in the
  referent" in §3.2), so `Heap::alloc_record` takes a type of that count
  alone, in every build. Its word has a tag of its own (§3.2). `Heap::write_record_field`, beneath the funnel, writes a field.
- **Multiple values** (5d.5; `heap/block_values.rs`): `header(n), v₀…`, the
  same size, in the apart lane, since a consumer takes one to pieces at once.
  Nothing writes one after it is made. One value is itself and no object
  (`Heap::values_from`).
- **The VM's continuations** (5d.6; `heap/block_continuations.rs`), a kind
  for a full one and a kind for a delimited one: `header(n), w₀…`, the same
  size and lane, over 8 KiB, 1,023 words, in the large-object space. The
  words are the VM's (`docs/VM_RUNTIME.md` §2.6), each a value or a fixnum.
  `Heap::alloc_vm_continuation` copies them from the live register stack
  into the object, with no vector between, and lends the payload once to the
  caller, before a word names the object, for its last writes: the copy's
  dead registers and its outermost frame's distance. Nothing writes one
  afterwards. `Heap::vm_continuation_words` answers a `VectorElements`, as a
  vector's accessor does, which reads each word in place by value.
- **Ephemerons** (5c.10; `heap/block_ephemerons.rs`), in the small-object
  space's pairs' lane, since a program keeps them in the lists and tables it
  keeps: 32 B, a header, the key, the datum and a link, the collector's own
  word, fixnum 0 outside a collection. `MarkRegion`'s marker resolves one as
  it does any of its model's, on a chain through the links where the
  key is in the blocks too, and breaks one by writing `BWP`, `0x31`, into its
  key and datum, which `Heap::ephemeron_state`, the one read of the pair,
  answers as broken: no program sees the word.
- **Vectors** (5d.2, #1056; `heap/block_vectors.rs`): §6's `header(len),
  e₀…`, `8 + 8n` bytes rounded up to a granule, the padding fixnum 0. One of
  at most 8 KiB, 1,023 elements, is in the small-object space's pairs' lane,
  and a longer one in the large-object space. Its word is its address under
  the tag `0110`. Every constructor
  takes the bytes first and writes each element once, from a slice, a fill,
  a function of the index (`Heap::alloc_vector_with`) or other vectors'
  slots (`vector_copy`, `vector_append`); none takes a `Vec`. An index past
  the length answers `None` or panics, and never reads the padding.
- **Strings** (5d.3, #1056; `heap/block_strings.rs`): §6's `header(len),
  u₀…`, a UTF-32 unit of four bytes a character (the owner's ruling D1a (a)
  on #1056), `8 + 4n` bytes rounded up to a granule, the padding 0. One of at
  most 8 KiB, 2,046 characters, is in the small-object space, and a longer
  one in the large-object space. Its word is its address under the tag
  `1100`. A unit is always a
  character: the constructors and the stores take a `char`, or copy a
  string's units, so a release build reads one back unchecked and a check
  build refuses one that is none. `string-ref` and `string-set!` take one
  step whatever the character, and a store owes no barrier and is no slot of
  the funnel, since a string holds no reference. A string port gathers its
  text in a Rust buffer, as before, and makes a string when it is asked.
- **Bytevectors** (5d.3; `heap/block_bytevectors.rs`): `header(len), b₀…`,
  `8 + n` bytes rounded up, in the same spaces, 8,184 bytes the longest small
  one. Its word is its address under the tag `1110`. What the
  two kinds share is in `heap/block_units.rs`: their allocation, which writes
  each unit once from a slice, a fill, a function or other objects' slots;
  the checks of an accessor; and a copy between two objects or within one,
  right where the ranges overlap, with no buffer between.
- **Error objects** (5c.10; `heap/block_conditions.rs`), §6's conditions, in
  the small-object space's apart lane, since most are caught and dropped at
  once: 32 B, a header, whose payload says which kind of error it is, the
  message, a string, the irritants, a list, and a custom kind's name, a
  string, or `#f`. The string and the list are the object's own:
  `Heap::get_exception` copies them, so a program that changes what
  `error-object-irritants` answered changes no error object. A predicate
  reads the header alone (`Heap::exception_kind`).
- **Record types** (5c.10; `heap/block_record_types.rs`), in the non-moving
  space: §6's 64 B, of which the name, a symbol, the fields' names, a vector
  of symbols that is the type's own, and their count are in use, and the
  parent, the uid, the flags and the pointer mask are at rest until something
  reads them. A record's `equal?` hash starts with its type's name's hash,
  where it was the type's slot until 5c.10: an address would change a table's
  order from run to run.
- **Identifiers** (5c.10; `heap/block_identifiers.rs`), in the small-object
  space's pairs' lane, since the lists that program text is hold them: 32 B, a
  header, whose payload is the scope set's id (§9.9) and the two flags,
  `written` and `relinked`, the name's symbol, and the location's id (§9.1).
  Neither id is a value, and each table's sweep must know which entries live
  identifiers name, so the location's word has a role of its own in the
  layout table, `entry`: the marker hands it, with the header, to the
  function `note_entries:` names, which sets both bits in the walk state. It
  has no heap to lend there, so a set's scopes, which decide whether an
  introduced definition lives (§9.10), are read by the walk state's drain.
- **Syntax objects** (#1640; `heap/block_syntax.rs`), in the same lane: 32 B, a
  header, the datum, the home, and a word of ids, an `entry` as an identifier's
  location is. That word and the header's payload together hold the ids of two
  sets of scopes and of the location (§9.11). Only the tests make one yet.
- **Ports** (5c.10; `heap/block_ports.rs`), in the small-object space's apart
  lane, most being string ports a program drops: 16 B, a header and the number
  of the port's entry in the `PortTable` (§4.6), a fixnum no walk follows.
- **Macros** (5c.10; `heap/block_macros.rs`), in its pairs' lane: 32 B, a
  header, whose payload counts the relinks the macro carries (§9.6), its
  payload's id (§4.6), as a handle's, its literals, a vector of its own or
  `#f`, and its template scopes' set's id (§9.10), an `entry` as an
  identifier's location is.

**Every heap reference is an address** since 5e.1
(#1057): `is_object` is a test of the tag, and `get_object_type` reads the header
or, in a record, the type. From 5c.2 until then a `111` word could be an
arena's index too, and any of its bits 36–47 set told an address from one
(#1052's rule), which a placement rule for the reservation kept true (§6.4);
both went with the arena. A binding record is told from the frame-only import
marker by `Record::is_record`, the one test of its representation
(`binding_record.rs`).

**What core counts.** The blocks keep no count of what a major freed, so
core figures it from a total: what a sweep freed is the bytes the last one
kept (`bytes_kept`) and those allocated since (`block_bytes_since_gc`), less
what this one marked, but for the code descriptors', which their store
counts. The bytes allocated are charged where a buffer is refilled, since
5e.4 (#1057, §6), and an allocation counts nothing. The objects freed go the
same way (`objects_kept`, `allocs_since_gc`) in a build that counts each
object as it is made, a check build or the census's (`COUNTS_OBJECTS`); in
any other `GcStats::last_swept` is 0. No allocation counts its kind: the counts by kind went
at 5e.3 (#1057), and the marker keeps its own
(`MarkRegion::last_marked_of`, 5c.4), from which core reads the
descriptors'. L is still 16 B a live pair. `(gc-stats)`'s
`committed-bytes` counts each committed block whole, less those given back
to the system since (§4.5), and `metadata-bytes` the blocks' metadata.

**A pair's liveness after a major** is the collector's: the mark bits keep
no pairs (`Judge`), and `Heap::survives` asks
`MarkRegion::is_marked`, which reads the granule's mark against the epoch,
right after the major and before anything allocates. Teardown's bits judge
every pair dead (`Judge::Dead`), so its placeholder pass empties every
store; it frees no pair, which holds no `Rc` and goes with the reservation
when the heap drops. The reference marker of the tests
(`heap/reference_marker.rs`) keeps its own set of the objects' addresses.

**The identity hash** (`Heap::tagged_value_hash_identity`, which `eq?`
tables use) of an object in the blocks is `Regions::identity_hash` (5c.7,
#1055; O1 (a), `PRD/GC_PRD.md` §9.8): SplitMix64's finalizer, under a fixed
seed, of the object's distance from the first data byte. The distance is not
from the reservation's base, since the data starts on a block and so lies
further from some bases than from others. A program that allocates alike
hashes alike in every run and on every heap. The first asking sets `HASHED` in
the object's start byte, which marking keeps and the sweep clears with the
rest of a dead object's bytes: nothing moves before stage 8, which will copy
the hash of an object so marked with the object. `equal-hash` gives the same
hash to an object `equal?` does not look into. A check build refuses a stale
word, whose byte may be another object's. A symbol hashes by its name instead (5c.6,
#1055): a fixed-seed hash the symbol holds (`symbol_name_hash`), the one
`equal-hash` gives it too, the same in every run and heap. A program can keep
a symbol's hash and drop the symbol, and once the symbol table is weak the
symbol it makes again from the name has another word.

**The word's tag is §5's final one** since 5f.3 (#1058;
`crates/patina-core/src/tagged_value.rs`). The low three bits say what a word
is: `000` a fixnum; `001` any other immediate, told by its low byte, a
character's `0x41` among them; `010` and `011` a flonum with no box (§3.0);
and bit 2 set a heap reference, so `is_heap_pointer` is a test of one
bit, which a barrier's filter will be too (`GcAttrs::value_filter_bit`). A
reference's low four bits are its tag, over a 16-aligned address:

| Tag | Kind | Header |
|---|---|---|
| `0100` | pair | none |
| `0101` | VM closure | none |
| `0110` | vector | yes |
| `0111` | record | none |
| `1100` | string | yes |
| `1101` | symbol | yes |
| `1110` | bytevector | yes |
| `1111` | every other kind, told by its header | yes |

So a type test of the first seven reads no memory. `TaggedValue::is_object`
answers for the kinds `Heap::get_object_type` tells apart, those on `0111`,
`1101`, `1110` and `1111`; `is_headered` for `1111` alone. The tags are
`TaggedValue`'s `TAG_*` constants, which the allocators make words with, and a
`const` in `heap/layouts.rs` holds each to the tag its kind is declared on.

A long symbol's name is a host payload, on a tag the barrier may skip. So the
table lets a kind on a pointer-free tag hold a payload's id where nothing
writes it after the object is made (`never_barrier`); the marker asks the kind,
not the tag, and still visits it.

From 5b.5 to 5f.3 a word kept the three-bit tag it had before stage 5 (a pair's
`011`, a vector's `100`, a string's `101`, a closure's `110`, any other's
`111`), which the table read through a map to the final ones. The map is gone.

**A length in the referent** (5c.4, #1055). §6's VM closure has no
header: word 0 references its code descriptor, which counts its free
variables. So a headerless kind with a tail of values may say where its
length is read instead of a header (`TailLength::Referent`,
`declare_layouts!`'s `length: bits LO..HI of KIND.FIELD`): bits of a fixed
word, fixnum or raw, of the object its word 0 references, which must be of
a headered kind of the table, never barriered (`LayoutTable::new` checks
it). `object_at` sizes such an object by validating the referent as it
validates any word (a kind on its tag, a block of a swept or the immortal
space, a header of that kind, its fixed words inside the block) and reading
the bits, so the extent stays inside the block whatever the referent says;
a referent it refuses refuses the object, and a check build names a
referent the poisoning sweep freed. The marker then scans the tail to the
extent's end, less a moved hash's granule, without reading the referent
again: a padding word is fixnum 0 (Invariant W). The rescan traces a
headerless object's words to its `END` as before, and the lazy sweep
reads no object. What no check can test, that the word read never changes
under a live object and that word 0 is written only as the object is made,
is the model's promise (`LayoutPromise`'s fourth clause). A live object's
referent is always readable: a sweep frees only what the marking before it
left unmarked, and the object, which reaches its referent, was marked
then. `TestModel`'s `Proc` reads bits 3 to 19 of its `CodeDesc`'s `meta`.
Core's VM closure reads bits 23 to 39 of its descriptor's `meta` since
5c.4's second PR: the descriptor packs its constants' number (bits 3–23),
its closures' words after their descriptor's (23–39) and the free variables
they hold in place (39–55) into the one fixnum word, so no descriptor grows
(`heap/block_code.rs`' `ClosureCounts`). `Heap::alloc_vm_code` writes it as
it makes the descriptor, and `release_vm_code` never touches it. A closure
of more free variables than the small-object space's 8 KiB holds, more than
1,022, keeps them all in a vector, its one word after the descriptor's: its
descriptor counts one word and none in place.

A record's length is its type's `nfields` (5d.5, #1056) by the same clause.
The marker validates a referent once a marking, not once for every object
that names it: it keeps the size it found, by the object's word 0
(`Marker::counted`, 16 slots), and sizes the next object of the same kind and
word 0 from there, since a marking frees nothing and nothing writes a count
while it runs. It scans the two kinds as it scans a vector, every word a
value. A million live records of four fields took 16.7 ms to mark without
this and 13.3 with it, where vectors of their shape take 10.3, and in the
object arena, before 5d.5, they took 8.2, and 0.4 to sweep (2026-12-23).

**Tests say "swept", not "on a free list"** (5b.4, #1054). A pair never
reaches a free list, and is charged with the whole hole its refill takes
(5e.4, #1057). So a test shows that a collection reclaimed
something with `Heap::was_swept` (test-support), which a pair answers from
its granule (5b.5): in a check build its stamp is stale, the granule having
moved a generation when the pair died; in a release build the granule is
unmarked. So it is read right after the collection. The sentinels' decoy
and `assert_freed` go through it. The pairs'
controls read a freed pair's stale stamp, the poison the marker meets
through a root naming one, and a granule reused by another pair past a
check build's quarantine of two majors (`heap::check`'s `reused_pair`).

### 3.3 Environments live outside the heap

An `Environment` (`crates/patina-core/src/environment.rs`) holds its simple
bindings (`Bindings`) and its scoped ones (`ScopedTable`), each behind a
`RefCell`, its parent's `Rc`, and what few environments need in
`RareTables`. A namespace's entries are binding records (§4.7), and a
frame's are values.

Environments are `Rc`-linked Rust structs, **bidirectionally entangled** with
the heap:

- **env → heap:** bindings hold `TaggedValue`s (words, no ownership).
- **heap → env:** through the heap's host payload table,
  `EnvironmentSpecifier` (its environment, since #992), `Closure` (a
  tree-walker closure's env, since #990), `CpsContinuation.env` (a
  capture's, since #988) and `Macro` (its body's
  `CompiledMacro.definition_env` and each `foreign_expansions` environment,
  since #1026) all hold owning `Rc<Environment>`. A VM closure holds none since #836: its
  code's namespace is held by its unit's link table (`LinkTable.namespace`),
  outside the heap, which the closure reaches through its code's
  descriptor, which holds and traces the table (§5.2, §8; #942, #943).

An environment's derived trace (#686) reports its edges: the
word in each slot, plain and scoped, which in a namespace is the binding's
record, so that its cell and value are marked as the pairs they are; each
cell a frame imports. No edge of a namespace's leaves the parent chain for
a macro expansion's sake since #837's second PR: **relinking installs
nothing in an environment.** A relinked identifier's target is a binding
record that travels with the syntax: in the literal pool of the form that
expanded it (§9.7), in the code that form emits, and, for a generated macro
that keeps the identifier, in the macro's relinks, its host payload's
since #1026 (§5.3, §9.6),
each traced as the record it is. Until then an expansion left a
macro-expansion alias in the use site's namespace, in a side table. A
variable's named the environment the macro was defined in, by `Rc`, and was
never removed, so a replaced library's namespace stayed for good (§8's
R-A). A keyword's held its target's binding record (the owner's ruling R6),
which reaches its cell and the macro, whose `definition_env` is the
environment it was defined in, so a replaced library whose own keyword an
expansion had relinked stayed too (R-B). Both go now, by the owner's
ruling (a) of 2026-11-16 on #837's question 4 (`macro_definition_env.rs`'s
`a_relinked_keyword_keeps_no_definition_namespace` and
`a_relinked_imported_keyword_leaves_nothing_of_the_replaced_library`; the
holder audit's `relink-variable` and `relink-keyword` rows, §8). The alias
tables and that edge went with the PR's last part (`alias_bindings`,
`AliasHome`, `RareTables::relink_aliases` and the methods over them), so an
environment's own trace reaches no other environment, and the
collector's walk (`walks::visit_env_chain`) follows only its parent chain.
So a record can outlive the namespace whose slot or scoped entry it was,
held by code that links it or by a macro that carries it, which the
`binding-records` statistic, a sum over the live namespaces, does not count
(nor `cells` its cell, once no live namespace's record names it as its
own). An
import is no such edge: it is the exporter's cell, which the importer's
record names, or a frame's import table holds, and which the trace marks
like any value, so an importer keeps the cell and not the library's
environment (§4.7, #834). One more value sits beside the slots: the
environment's mutable specifier, which `interaction-environment` and `load`
hand out again rather than allocate per call (#615), and which is live
exactly as long as the bindings are. One edge outside `Environment` is
**counted** among a namespace's holders rather than replaced (#837): a live
macro that a macro of another library generated keeps its generator's
environment through `CompiledMacro.foreign_expansions`, which early binding
reads for the record a later expansion links. A replacement would release
nothing where the template names a procedure of the generator's library,
since its closure keeps the namespace anyway, and would need every name a
later expansion asks about, so §8 lists the edge among a replaced
namespace's holders (the owner's ruling of 2026-11-16 on #837's first PR) and a
later narrowing can trim it
(`PRD/GC_PRD.md` §17.2). A host namespace (#835), the
namespace `Interpreter::new_environment` answers, whose parent is the global
namespace, is traced as any namespace is, and has one table more: its
read-through records (`RareTables::read_through`, §4.7), whose derived trace
reports the table's `unbound` cell and each record, a pair the collector
follows to the global namespace's record it reads through. A namespace's
placeholder store (`RareTables::placeholders`, #836), its placeholders or a
host namespace's read-through records over a parent placeholder, is skipped
by the derive: those entries are weak, and a link table's trace is what
marks one (§4.5, §4.7). The trace leaves out the parent.
`walks::env` records an environment in the visitor's walk state
(`TreeWalks`, D1 (b) on #1053) and queues it, deduplicated by
`gc_identity`; the marker's drain walks each queued one with
`walks::visit_env_chain`, which follows the parent chain by reference,
without recursing: an environment's trace reports to the marker itself,
which marks each value and queues each environment its walk state has not
seen. Anything that gives an environment another way to reach a value
held elsewhere is a new field, which does not compile until its type has a
trace or it is skipped with its reason.

### 3.4 Why moving/compacting GC is off the table

Raw words escape `TaggedValue` into places a relocator cannot see or would
have to be taught about:

1. The heap's intern table mapped names to bare `HeapIndex` until 5a.0.7
   (#1053); it holds each symbol's word, as `core_syntax_table` does.
2. Syntax provenance in `Heap` keyed the locations of lists, vectors and
   strings by `tv.raw_bits()` until #793 deleted it. An identifier holds its
   location's id since #791 (`heap/documents.rs`), and a list is located by
   its head since #792; neither names a raw index.
3. `eq?`/`eqv?`/hashing compare raw bits.
4. The VM reads a code descriptor's constants through a cached address.
5. Environment binding maps reachable only through `Rc` graphs.

`CallFrame.closure` was another, a bare object-arena index, until it became
a value (#682); so were a `CompiledMacro`'s literals, until they moved into
its macro object (#718, §9.6).

Non-moving is therefore a hard constraint, and the `Collector` trait should
assume it (future implementations may be generational or incremental, but not
moving).

---

## 4. Architecture

Three layers. The tracer lives with the heap (it is intrinsic to heap layout);
roots live with their owners; policy is swappable.

```
┌────────────────────────────────────────────────────────┐
│ Collector<M> contract (patina-gc, 5a.3; test impls)    │  policy: when / how
│   └─ core's MajorGc, a driver of MarkRegion<CoreModel> │
├────────────────────────────────────────────────────────┤
│ RootProvider trait + RootSet (patina-gc, since 5a.3)   │  what is live
│   ├─ lent: VmState               (patina-vm)           │
│   ├─ lent: evaluator, the step   (patina-tree-walker)  │
│   └─ registered: LibraryRegistry (patina-runtime),     │
│                  through core's WeakRoots              │
├────────────────────────────────────────────────────────┤
│ MarkRegion over the spaces (patina-gc)                 │  mechanism
│   ├─ marker, by core's layout table (`CoreModel`)      │
│   ├─ core's payload table and epilogue steps           │
│   └─ classification; the lazy sweep, by the allocator  │
└────────────────────────────────────────────────────────┘
```

The contract's `Collector<M>`, `Roots`, `MutatorSet` and `PinToken` are
`patina-gc`'s since 5a.3. Core's `MajorGc` (`heap/gc.rs`), which its driver
calls, is crate-private, and since the switch (5a.12c) marks through
`MarkRegion<CoreModel>` (`heap/major.rs`), calling `MarkRegion`'s inherent
`major_with_steps`, which is lent core's epilogue steps and is an `unsafe
fn`, since the steps read core's heap while the major holds its spaces.
Nothing outside a test implements `Collector<M>` at
5a's end: `patina-gc`'s conformance suite (§11 item 10) drives
`MarkRegion<TestModel>`, `NullGc` and its reference collector through an
adapter over what a collection is lent today (`conformance::UnderTest`),
and moves onto `Collector` with the impl. The production
`MarkRegion<CoreModel>` is not in the suite: `heap::fixpoint_tests` holds it to core's own marking
and sweep instead.

### 4.1 Traits

```rust
// patina-gc::layout and patina-gc::visit (5a.3's PR 4b)

/// A heap's object model: its layout table, the walk state its visitors
/// answer and the heap they lend. `declare_layouts!` implements it, with its
/// data-only `walks:` and `heap:` clauses (`()` where left out); core's
/// `CoreModel` names `walks: TreeWalks; heap: Heap;`.
pub unsafe trait ObjectModel: Sized + 'static {
    const LAYOUT: &'static LayoutTable;
    type Walks: WalkState<Self>;                        // D1 (b), Q2 (B)
    type Heap: 'static;                                 // Q1 (d)
    fn drain_walks<V: SlotVisitor<Self> + ?Sized>(v: &mut V) -> bool {
        <Self::Walks as WalkState<Self>>::drain(v)      // provided: never override
    }
}

/// A model's walk state (Q2 (B)): the drain lives with its state, as in
/// boa_gc and gc-arena. It holds no heap pointer (Q1 (d)): `walks()` lends
/// it to safe code, which may take, swap or keep it. The drain is the
/// collector's alone (decision 10 on #1053).
pub trait WalkState<M: ObjectModel>: Default + 'static {
    fn drain<V: SlotVisitor<M> + ?Sized>(v: &mut V) -> bool { false }
}
impl<M: ObjectModel> WalkState<M> for () {}

/// What a root provider and a trace report their values to (#682,
/// `PRD/GC_PRD.md` §14): each value where it lives, as a slot, or by copy,
/// pinned. Structures outside the heap shared through `Rc` are handed to
/// the embedder's walks (core's `heap/walks.rs`, D1 (b) on #1053), which
/// record each once in the visitor's walk state. A host payload is reported
/// by its id, only by the marker's object arms. An `unsafe trait` (D3b (a)),
/// over the collector's `HeapSlot` and `Word` (D3 (a)).
///
/// # Safety
///
/// An implementation promises, for every report it takes:
/// 1. Per-slot identity: after the visit each slot holds the word it held,
///    or the word of the same object at its new address; never any other
///    word (the VM reads a frame's code word back unchecked).
/// 2. Its walk state: `walks` answers the visitor's own, or, for a
///    collector's marker, the state `collect` was lent (for completeness;
///    nothing unsafe reads it).
/// 3. The heap it lends: `heap` answers `None`, or a heap that stays alive,
///    and is not mutably borrowed, across all of the visitor's reports, for
///    as long as the visitor lives, and that is the heap whose objects the reported words name.
pub unsafe trait SlotVisitor<M: ObjectModel> {
    fn slot(&mut self, slot: &HeapSlot);                // precise, updatable
    fn slots(&mut self, slots: &[HeapSlot]);            // a register file
    fn pinned(&mut self, word: Word);                   // precise, never moved
    fn host(&mut self, id: HostId);                     // a heap object's payload
    fn ephemeron(&mut self, ephemeron: Address, key: &HeapSlot, datum: &HeapSlot);
    fn guardian(&mut self, entry: Address, obj: &HeapSlot, rep: &HeapSlot) {
        unimplemented!("guardians come at stage 7 or later")  // D16
    }
    fn walks(&mut self) -> &mut M::Walks;               // its walk state (§9.4), clause 2
    fn heap(&self) -> Option<&M::Heap> { None }         // the marker's heap (#943), clause 3
}

// patina-core::heap::gc

/// Core's name for a visitor over its model, the bound `Trace`, the walks
/// and `#[derive(Trace)]`'s tokens (`::patina_core::SlotVisitor`) name; a
/// root provider is lent the gc trait's object, `DynSlotVisitor`. It cannot be
/// implemented otherwise: a visitor writes
/// `unsafe impl GcSlotVisitor<CoreModel> for V`, through core's re-exports
/// of the gc trait and the model, for a crate with no patina-gc dependency
/// (the VM).
pub trait SlotVisitor: patina_gc::SlotVisitor<CoreModel> {}
impl<V: patina_gc::SlotVisitor<CoreModel> + ?Sized> SlotVisitor for V {}
pub use patina_gc::SlotVisitor as GcSlotVisitor;

/// Core's walk state for one visitor, `CoreModel::Walks`: the dedup sets
/// and queues of the environments, continuations, continuation environments
/// and code shared off the heap, and a marking's frame account (#991). A
/// default one, a test visitor's, records and queues and is never drained.
/// It holds no heap pointer or reference (Q1 (d)); a check build's account
/// holds the ledger by `Rc`, so a swapped account fails settlement.
pub struct TreeWalks { /* seen sets, three queues, Option<FrameCount>, check-build `draining` */ }
impl patina_gc::WalkState<CoreModel> for TreeWalks { /* `walks::drain`; a nested drain panics in a check build */ }

// Core's walks, crate-private functions over any visitor: `walks::env`,
// `continuation` and `cont_env` record and queue; `expr_literals` walks
// code's literals at once, memoized; `walks::drain`, `TreeWalks`' drain,
// which only the marker runs (`CoreModel::drain_walks`), walks one queued
// item, environments first.

/// The collector's marker, one `SlotVisitor<CoreModel>` (an `unsafe impl`: it stores
/// into no slot): it marks a slot's value and a pinned value alike, since
/// nothing moves yet. It is `patina-gc`'s `space::marker::Marker`, over the
/// model's layout table. Core's tests keep a second, `ReferenceMarker`
/// (`heap/reference_marker.rs`, `#[cfg(test)]`), which traces by the
/// hand-written `trace_children` and by rounds, and which
/// `heap::fixpoint_tests` hold the major to.

/// The trace of a Rust structure outside the heap that holds values,
/// derived, never written by hand (#686): `#[derive(Trace)]` traces every
/// field through its type's `Trace`, leaves one out only by
/// `#[trace(skip, reason = "…")]`, walks an enum's `#[trace(tail)]`
/// chain of pointers to `Self` in a loop, and grows the stack where a tree nests
/// (`#[trace(grows_stack_if = method)]`). The leaves are the visitor's:
/// `TaggedValue` pinned, `ValueSlot` a slot, and an environment, a
/// continuation, a continuation environment or code handed over whole.
/// Names, scope sets and scope ids trace as nothing; integers have no trace.
pub trait Trace {
    fn trace<V: SlotVisitor + ?Sized>(&self, v: &mut V);
}

// patina-gc::visit and patina-gc::roots (5a.3's PR 4c)

/// Which collection a provider reports for (§14); every one is `Major`
/// until generations come, and nothing reads it before stage 7.
pub enum RootPass { Minor, Major }

/// Implemented by anything that owns live values (#682): registered with
/// the heap's `RootSet` for every collection until its token drops, or lent
/// to one collection by the running machine — the VM's `VmState`, the
/// tree-walker's evaluator and in-flight `StepResult`. An `unsafe trait`
/// (D3b (a)), generic over the model.
///
/// # Safety
///
/// An implementation promises, in every call:
/// 1. Completeness: it reports every live value it owns, each where it
///    lives or, where nothing may move it, by copy. A provider that reports
///    through the embedder's traces rests this on them, a safe trait
///    (whether `Trace` and `WalkState` become unsafe goes with 5b,
///    decision 13 on #1053).
/// 2. Its own values: words of the values it holds, and slots it owns. Safe
///    code can still forge a word through a safe trace; the marker accepts
///    any word without UB (bounds-checked), a logic error until 5b.
/// 3. The lend: it lends the visitor only for the call, to its own traces
///    and helpers, and keeps nothing of it, the walk state included.
/// 4. Readiness: `ready` answers false whenever a report could not be made
///    now; after it answers true, the call that follows makes every report.
///    It is asked only of registered providers: a lender (a machine at its
///    safe point, `collect_for_tests`) guarantees its providers are ready.
pub unsafe trait RootProvider<M: ObjectModel> {
    fn trace_roots(&self, pass: RootPass, v: &mut dyn SlotVisitor<M>);  // D4: not `trace` (E0034)
    fn ready(&self) -> bool { true }  // D5: a collection waits for every registered one
    // No other hook: the rounds a provider took in the fixpoint went with
    // what they served — VM code ids at 4e.3 (#943), and the continuation
    // ids and the weak tables' pruning (`trace_weak_ids`, `sweep_weak`) at
    // 4e.5 (#945, §9.5).
}

/// The providers registered with one heap (`Heap::root_set`), behind a
/// `HeapTable`; a hand-written `Default`, since a model need not be one.
pub struct RootSet<M: ObjectModel> { /* HeapTable<Providers<M>> */ }
impl<M: ObjectModel> RootSet<M> {
    pub fn register(self: &Rc<Self>, p: Box<dyn RootProvider<M>>) -> RootToken<M>;  // D19
    pub fn registered(&self) -> usize;
    #[doc(hidden)] pub fn ready(&self) -> bool;                         // core's safe points
    #[doc(hidden)] pub fn snapshot(&self) -> Vec<Rc<dyn RootProvider<M>>>;  // one collection's list
}
/// Dropping it unregisters the provider; it holds the set weakly.
pub struct RootToken<M: ObjectModel> { /* Weak<RootSet<M>>, id */ }

// patina-core::heap::gc and heap::weak_roots: every old path kept

pub use patina_gc::{RootPass, RootProvider};  // core's providers: `unsafe impl RootProvider<CoreModel> for P`
pub type RootSet = patina_gc::RootSet<CoreModel>;
pub type RootToken = patina_gc::RootToken<CoreModel>;
pub type DynSlotVisitor<'a> = dyn patina_gc::SlotVisitor<CoreModel> + 'a;  // what a provider is lent

/// Q3 (a) on #1053: the adapter a `#![forbid(unsafe_code)]` crate registers
/// what it owns through. It holds a `RefCell` weakly, reports what `T`'s
/// `Trace` reports, and is not ready while `T` is borrowed mutably.
pub struct WeakRoots<T: Trace + 'static>(Weak<RefCell<T>>);
unsafe impl<T: Trace + 'static> RootProvider<CoreModel> for WeakRoots<T> { /* … */ }

// patina-gc::collector, ::roots and ::pin (5a.3's PR 5): declared; nothing implements Collector before 5a.8

/// T2-13a (a) on #1053: every method but `collect` takes `&self`; only the embedder's driver reaches
/// `collect`. `# Safety`: PRD §9.9's order; every provider of `roots` traced with the pass, nothing kept past the
/// call; the marker walks with the `walks` it is lent; PRD §14's obligations; only cell or atomic `Mutator`
/// words written; allocation never collects; pins hold.
pub unsafe trait Collector<M: ObjectModel>: Sized + 'static { /* PRD §14 */ }
pub struct Roots<'r, M: ObjectModel> { /* lent, then registered; the copy drops with the view (D6 (a)) */ }
pub struct MutatorSet { /* registered `Mutator` addresses; `mutators()` yields `&Mutator` (D7 (a)) */ }
pub struct ThreadGcState { pub ran_since_gc: bool, pub watermark: usize, pub stack: Range<Address> }
pub enum CollectionKind { Major }   // core's `CollectKind` (D14), re-exported at its old path
pub struct PinToken { /* Weak<PinTable>, obj; `inert` for a collector that never moves (D17) */ }
// AllocKind and Oom are placeholders until MarkRegion implements the contract; WeakRegistry has `finals` since 5a.7; HeapError
// answers a failed reservation or, since 5a.6, a carve too small for one block (D15).

/// Core's `MajorGc` (`heap/gc.rs`), crate-private, which its driver
/// (`drive_collection`) calls. Non-moving is a contract. Automatic policy
/// is a threshold (bytes for the adaptive default, polls for stress;
/// `GcThreshold`) that the controller installs into the heap (§6), so a
/// safe point never asks the collector anything.
impl MajorGc {
    // `providers`: what the machine lends, then the copy of the registered
    // ones that the driver took. The answer, `Collected`
    // (stats, external bytes, frame bytes), carries the stats, the
    // external-byte reading, for the record, and the frame bytes the
    // marking counted, which the driver settles the frame account from
    // after the collection and before it drops the copy (Q1 (A) on #1053).
    fn collect_accounted(&mut self, heap: &mut Heap, providers: &[&dyn RootProvider<CoreModel>]) -> Collected;
}

/// In `patina-gc` since 5a.3 (#1053), re-exported by core at its old path.
pub struct GcStats {
    pub collections: u64,
    pub last_marked: usize,            // live objects, of every kind
    pub last_swept: usize,             // freed ones, in a build that counts them (5e.4)
    pub last_pause_micros: u128,
    pub last_phases: PhaseTimes,       // §6.2
    pub complete: bool,                // §14's completeness obligation
}
```

Notes:

- `walks::env` exists because environments are not heap objects; the
  dedup set in `TreeWalks` (keyed by `gc_identity`) is essential — every tree-walker closure
  points at its environment, and every VM unit's link table at its
  namespace, and without dedup marking would be quadratic.
- A provider reports a value as a slot where it lives: the VM's
  registers and its frames' closures, all words of a register stack
  (#908), its frames' code words and the running code's slot (#942), and
  the literal pool's and link tables' entries. The visitor takes a
  `HeapSlot`. Every one of them is a `patina_core::ValueSlot`, a
  `HeapSlot` of its own read and written as a `TaggedValue`, whose `Trace`
  lends the slot itself in both builds: core's tables (5a.12a's PR 1,
  #1053), the VM's running code (PR 2) and its register stack, the live
  stack's reservation and a vector-backed stack's words alike (PR 3). A
  capture's copy of the frames, words in its heap object's payload, is
  walked as a run of slots through `ValueSlot::from_mut_slice`, over the
  exclusive borrow. The slot goes only to a visitor, so `ValueSlot::get`
  reads back a word core made. So every slot site — the VM's frame walk,
  its running code, the literal pool — calls `Trace`, and a run of slots
  is one `slots` report. The plain build's cast of a `Cell<TaggedValue>`
  to a slot (`HeapSlot::from_cell` and `from_cells`, D3 (a) on #1053),
  which bridged the storage until then, went at 5a.12a's PR 4, and a
  `Cell<TaggedValue>` has no `Trace`: a structure that holds a value a
  collection may move holds a `ValueSlot`. A pinned value goes as its `Word`
  (`TaggedValue::to_word`); `TaggedValue::from_word`, crate-private and
  `unsafe`, is the marker's way back.
  Everything else is pinned until the stage that makes it heap data — code
  constants at 4e, environments and library exports at 4b — and the
  tree-walker's values always, its heaps never moving
  (`PRD/GC_PRD.md` §11.4). A test visitor that rewrites every slot and
  restores it, `every_slot_the_vm_reports_is_where_its_value_lives`, shows
  each slot is the value's home, not a copy.
- `collect` traces the providers registered with the heap's `RootSet` beside
  the slice the running machine lends it, lent first: the VM its `VmState`,
  the tree-walker its evaluator and current step. The contract's `collect`
  takes both as one view, `Roots` (D6 (a) on #1053), not inside
  `MutatorSet`, which lends only the carriers and threads. Every provider is
  traced with
  `RootPass::Major`. The library registry is registered, by each backend
  that makes one (`LibraryRegistry::register_roots`), as a core
  `WeakRoots` over it (Q3 (a) on #1053: `patina-runtime` forbids unsafe
  code, so it holds no provider impl of its own), and is not ready while a
  load holds it, so a collection then waits, as each backend's safe point
  waited for it before #682.
- Every table the heap keeps in Rust takes one wrapper, `HeapTable` (#687, addition C3; patina-gc's
  since 5a.3, which moved it there with the root set, and re-exported at
  core's `heap::table`, where its list of core's tables stays): the handle
  table's entries, its standard port parameters, the root set, the literal
  pool, the `PortTable` and the `FinalRegistry` (#785), the namespaces'
  placeholder stores and the heap's list of them (#836), the `CodeStore`
  (#942) and the `HostPayloadTable` (#987) now, and the thread table at
  stage 9. It is plain in the default build
  and the one place a `threaded` build puts a lock (`PRD/GC_PRD.md` §18.2,
  rule 9). Access is scoped to a closure and hands out nothing that holds the
  table, and code that is not the table's — a provider's `ready`, the drop of
  what an entry held — runs after the access ends. An access inside another
  panics, a read inside a read too, which a lock would deadlock on. Where
  carriers will register entries (`FinalRegistry`, `HostPayloadTable`), they
  add per-mutator young registration lists: C3's later half. The tables
  only the heap itself reaches joined at 5e.2 (#1057): `intern_table`,
  `core_syntax_table`, the scope-set table (§9.9, #788), the document tables
  (§9.1, #791) and the primitives. They were plain fields under the heap's
  borrow, which stopped guarding them once an allocation took the heap
  shared. The collector, which has the heap whole, reaches them with
  `HeapTable::get_mut`.
- **Allocation and the store funnel take a shared heap** (5e.2, #1057):
  `Heap`'s allocators and mutators are `&self`, the counters an allocation
  moves are `Cell`s, and `&mut Heap` means "may collect, sweep or tear
  down". So a reference into the heap (a symbol's name) that a shared borrow
  lends stays good across an allocation, which moves and frees nothing. No
  accessor lends an object's words as a plain slice, which a store through
  the shared heap would write under its reader: the deprecated
  `Cx::vector_slice`, `Cx::get_string_chars` and `Cx::get_values`, which
  did, went with the last of the exclusive stores. A context's methods, a
  namespace's step and the machines take it shared too, and so do the
  drain, a finished form's code (`release_vm_code`) and the calls that set
  the heap up.
- **The heap's cell** (`heap/cell.rs`; 5e.2, #1057) is no `RefCell`. It
  answers three kinds of access:
  - a **borrow** (`HeapCell::borrow`), counted in every build. A collection
    that meets one panics, and so does a borrow inside a collection. There is
    no `borrow_mut()`: nothing outside core could use one;
  - a **reach** (`HeapCell::reach`), a plain `&Heap` nothing counts. It is
    `unsafe`: its holder vouches that nothing collects, or tears the heap
    down, while it lives. A context reaches the heap for its whole extent
    (§7), and the VM reads a code descriptor's parts through one between two
    safe points;
  - **the heap whole** (`HeapCell::exclusive`, core's own), `&mut Heap`, at
    three places: the driver's collection at a safe point and its collection
    at a call, through `GcDriver::heap_whole`, and a heap's teardown. The
    teardown declines, and leaves the heap to its last handle, where a scope
    is open or the driver is out, as it does where a borrow is held. A run a
    host's `catch_unwind` cut short leaves the VM's state with the driver, so
    the VM's `Drop` gives it back first. A check build asserts at each that
    no context is alive.
- Borrow discipline: `collect` needs `&mut Heap`, so the driver holds the
  heap whole for the whole collection — which is exactly why safe
  points must be borrow-free (§7). But the environment walk
  (`walks::visit_env_chain`, through the environments' traces) and
  object-variant tracing read interiors: environments' binding maps, which are `RefCell`s. Those
  are *separate* cells from the heap's, so tracing them under the heap
  borrow is fine. A cell's value, a parameter's and a promise's state are
  words of the blocks (5c.5, 5c.10): the mark phase reads them as it reads
  any field, and the funnel writes them. An ephemeron's
  key and datum are words of the blocks too (5c.10), which only the marker
  writes, breaking it once the fixpoint is over and before the sweep. A
  record's fields, a plain field from 4g.6 (#1024) and words of the blocks
  since 5d.5, are written by `Heap::write_record_field`. No payload
  holds an `Interior` since 4g.6, and the type is gone.

### 4.2 Mark state

An object's mark is in the collector's metadata bytes (§6.4). `MarkBits`
(`heap/gc.rs`) is what else a marking leaves: its counts by kind, which judge
answers whether an object survived (the region, for a major), and one
bit-vector each for the scope-set table (#788), the document tables
(#791) and the syntax objects' sets (§9.11), sized to the table, whose bits an identifier sets for the set and the
location entry it carries. It is created fresh per collection; the marker's
walk state (`TreeWalks`, D1 (b) on #1053) owns the dedup sets and queues of
the structures shared off the heap and the frame account (#991). So there is
no clearing step and no idle memory between collections.
The scope-set table's bitmap, `scope_sets`, has id 0's bit set when it is
made: marking an identifier sets its set's bit, as marking a macro object sets
its template scopes' (#789), and the sweep frees every entry whose bit is
clear (§4.5, §9.9, #788). While a marking runs, its walk state holds this
bitmap and the locations', `sources` (`TreeWalks`' `MarkedEntries`), so that
an identifier and a macro, in the blocks, note theirs as they are marked
(5c.10, #1055). It was never the weak-id seam, which
4e.5 deleted (#945). The intern table was a root until 5c.6 made it weak
(§9.2): no trace reports its symbols, and a major drops the entries of those
it found dead before anything can look one up. The core-syntax markers, a
root until 5c.10, are immortal since. The heap's own roots, the hosts'
handles among them (`trace_heap_roots`, §5.3), are visited first; their
values can be anything, so they take the worklist, and their environments are
queued there and walked in the first drain.

### 4.3 Trace rules

Iterative worklist; immediates (fixnum, special, char) are skipped by `visit`.

*"No arena variant" below says when a kind left the object arena, which 5e.1
(#1057) deleted. A major traces every kind by core's layout table
(`heap/layouts.rs`); `trace_children` (`heap/gc.rs`), which the table must
match, is the reference walks': the tests' marker and the verifier.*

| Object | Children |
|------|----------|
| Pair | car, cdr |
| Vector (5d.2: in the blocks) | each element: the marker, by the layout table's tail of values, 256 words a pop; the reference walks, by `Heap::vector_elements` |
| String (5d.3: in the blocks) | leaf |

The other kinds:

| Kind | Children |
|---------|----------|
| a bignum (5d.4: no arena variant, nor has a ratnum) | leaf |
| a ratnum | its numerator and its denominator, each a fixnum or a bignum |
| a bytevector (5d.3: no arena variant) | leaf |
| a port (5c.10: no arena variant) | leaf: its `PortTable` entry's number (#785) |
| a prompt tag (5c.10: no arena variant) | `name`, a symbol of the name it was made with (4g.2, #1020), which the intern table does not hold, so this edge alone keeps it and a dead tag's name is swept with it; `id` numbers its written form. Identity is the word, on both backends: a VM prompt holds the tag's word, and so does a tree-walker `PromptFrame`, whose derived trace visits it |
| an identifier (5c.10: no arena variant) | `name`, its spelling's symbol (§9.1, #790): interned, for every identifier but a relinked one, whose symbol no table holds; either way this edge keeps it, since the table is weak (5c.6, §9.2); and no value besides: `scopes` sets its set's bit in `MarkBits::scope_sets` (§4.2, §9.9, #788) and `source` its location entry's bit (§9.1, #791), which the sweep reads; `written` and `relinked` are flags |
| a syntax object (#1640) | its datum, and its home, a namespace's specifier or an immediate for none; and no value besides: its two sets' bits in `MarkBits::syntax_sets` and its location's (§9.11), which the sweep reads |
| a complex number (5c.10: no arena variant, nor has a flonum, a leaf) | its real and imaginary parts |
| an error object (5c.10: no arena variant) | its message, a string, its irritants, a list, and a custom kind's name, a string or `#f`; which kind it is, in its header, is no value |
| a record type (5c.10: no arena variant) | its name, a symbol, and the vector of its fields' names, symbols (4g.5, #1023), which these edges keep, the intern table being weak (5c.6); its identity is its word, which `define-record-type`'s generativity needs |
| a record (5d.5: no arena variant) | `record_type`, its type's object (4g.4, #1022), which `%record-type-of` answers, so the type a program reads from a record is one object and an ephemeron keyed by it holds while the record lives; each of its fields, as many as the type counts |
| a parameter (5c.5: no arena variant) | traced by the marker from core's layout table, not by `trace_children`: its value and its converter, fixnum 0 where it has none; the reference walks trace it the same way (`Heap::trace_block_object`) |
| a promise (5c.10: no arena variant, nor has its box) | its box (4g.3, #1021): promises that SRFI 45's iterative forcing joins share one box: `Heap::promise_update` copies the inner box's state into the outer promise's box and re-points the inner promise at the outer's box, both through the funnel |
| a promise's box | delayed thunk / forced value, a word written through the funnel; beside it a fixnum that says which |
| a `values` object (5d.5: no arena variant) | each value |
| a captured variable's cell (5c.10: no arena variant) | inner value |
| a label placeholder, a syntactic keyword's marker (5c.10: no arena variants) | nothing: a raw label; a fixnum, and the marker is immortal |
| a VM closure (5c.4: no arena variant) | traced by the marker from core's layout table, not by `trace_children`: word 0, its code's descriptor (#942), then its free variables, the kind's tail, as many as the descriptor's `meta` counts (§3's length in the referent), a spilled closure's vector among them; the reference walks trace it the same way (`Heap::trace_vm_closure`). No environment: its unit's link table holds the namespace, which the descriptor traces (#836, #943) |
| a code descriptor (5c.3: no arena variant) | traced by the marker from core's layout table, not by `trace_children`: each of its constants, the kind's tail, nested descriptors among them, and through its host field its code store entry's link table, once a major however many of the unit's descriptors are marked, and any constants the entry holds (`CorePayloads::trace`, #943, #1055); the reference marker and the verifier by `trace_children` (`Heap::trace_vm_code`). A check build refuses a released descriptor that marking reaches (#943, "Code descriptors" in §5.2) |
| a primitive (5c.5: no arena variant) | nothing: it is immortal, and holds the fixnum of its index in the heap's table of primitives, whose name, arity and registry index are no value (a tree-walker closure is `Closure` since #990) |
| a symbol (5c.6: no arena variant) | leaf: its hash and its name; a long name's host payload, an `Rc<str>`, holds no value, and a major marks it traced as it does any other owner's |
| a macro (5c.10: no arena variant) | the vector of its literals, which its patterns and templates name by index (#718, §9.6), or `#f`; no value but its template scopes' set's id, whose bit it sets in `MarkBits::scope_sets` as an identifier does (§9.9, #789), and a count of its relinks, in its header; and its host payload (4g.8, #1026), the `Rc<MacroPayload>` the heap's `HostPayloadTable` holds under the object's `HostId`, named by its host field, which a major's marker hands to `CorePayloads` to trace, and the reference walks report by `host(id)` to `trace_host`, which clones it out under one short access and traces it with the table closed, inside `drain` and the one fixpoint (§4.6), by its derived trace: its body, `CompiledMacro`, with `definition_env` and each `foreign_expansions` environment (`walks::env`, queued) — the latter traced since #623; the registry also roots each while its library is registered, and since #834 nothing else need once a redefinition replaces it, since an importer holds the library's cells and not its environment (`CompiledMacro`'s derived trace, #686) — and each of its relinks' records (#837, §9.6: `CarriedRelink`'s derived trace, its spellings and scope id skipped by name) |
| a tree-walker capture (5c.5: no arena variant) | its host payload (#988), the `Rc<CpsContinuation>` the heap's `HostPayloadTable` holds under the object's `HostId`, named by its host field, which a major's marker hands to `CorePayloads` to trace, and the reference walks report by `host(id)` to `trace_host`, which clones it out under one short access and queues it in the walk state, walked inside `drain` and the one fixpoint (§4.6): env (`walks::env`, queued), `dynamic_winds` — each record's before/after thunks and the handlers of its `dynamic-wind` call (`DynamicWindRecord`'s derived trace, the one tracing point for a record wherever it sits: a stack, a continuation, or a `Jump` cont value), `exception_handlers`, `prompt_stack` — each frame's handler and the continuation below it (derived; the tag is a word, 4g.2), `captured_cont_env` (deduplicated worklist), `resume` (`ContValue`'s derived trace), body literals (§4.4) |
| a tree-walker closure (5c.5: no arena variant) | its host payload (#990), the shape's and the frame's `Rc`s the heap's `HostPayloadTable` holds under the object's `HostId`, named by its host field, which a major's marker hands to `CorePayloads` to trace, and the reference walks report by `host(id)` to `trace_host`, which clones them out under one short access and traces them with the table closed, inside `drain` and the one fixpoint (§4.6): the shape's derived trace, its **body-expression literals** (§4.4), walked once however many closures share the shape (#989), and the captured env (queued in the walk state) |
| an environment specifier (5c.5: no arena variant) | its environment, a host payload (#992), the `Rc` the heap's `HostPayloadTable` holds under the object's `HostId`, named by its host field, which a major's marker hands to `CorePayloads` to trace, and the reference walks report by `host(id)` to `trace_host`, which clones it out under one short access and queues it in the walk state, walked inside `drain` and the one fixpoint (§4.6); whether it is mutable is a bit of its header |
| a VM continuation, full or delimited (5d.6: no arena variant) | every word of its payload (#945), by the layout table's tail of values, as a vector's elements: the VM's head — its three extents, each a heap vector or `()` (#944), and fixnums — a full one's re-entry boundary ids, and its copy of the register stack, frames' code words and closures and registers among fixnums; a retired register (`DEAD_SLOT` in a check build) is no reference, and the marker passes over it as over a fixnum. Until 4e.5 these were `VmContinuationRef`/`VmDelimitedContinuationRef`, **weak keys** whose payload in `VmState`'s side tables was traced only for the ids marking reached, through the `RootProvider::trace_weak_ids` fixpoint (§9.5). A unit's link table is not traced by id since #943: the code descriptors whose entries hold it trace it as an edge, in the drain that marks them (`CorePayloads::trace` since 5c.3) |
| an ephemeron (5c.10: no arena variant) | **weak key** — neither field is traced on arrival unless its key is marked already, or is an interned symbol, which every reference holds (`ObjectModel::holds_key`); otherwise the pair waits on its key, chained through its link (5a.12b, #609), and its key *and* datum are traced when a mark of the key wakes it, in the same `drain`, so the work is linear in either order. Until 5a.12b the fixpoint ran in rounds after marking, each rescanning every pending pair, quadratic on a chain built against the marking's order. Unretained pairs are broken before the sweep, so a dead key's datum stops being a root: once the fixpoint is over, the marker writes `BWP` into both fields (PRD §9.9). The fixpoint is the ephemerons' alone since 4e.5 (#945): until then it shared its rounds with the continuation ids of the row above, since separate fixpoints lose a continuation payload whose ref only a late ephemeron retention marks (SRFI 124); a continuation is now an ordinary edge, which a retention's drain reaches. A closure only an ephemeron's datum reaches has its descriptor, and the unit's table, traced in the drain that follows the retention |

### 4.4 Expression-tree literals

Live procedures keep their code alive, and code embeds heap values:
`CpsExprKind::Literal(TaggedValue)` / `Quasiquote{template}`
(`crates/patina-core/src/cps_expr.rs:158,:324`). When the tracer reaches a
`Closure` or `Continuation`, it must trace the literals in the body
`Rc<CpsExpr>`. A `CoreExpr` holds no heap word: until its form is compiled,
its literals, and the binding records it links (#837), are its
compilation's literal pool's (§9.7). A `CpsExpr` holds words of both kinds:
its literals, and since #837 the record a `LinkedVar` or `LinkedSet` reads
or writes (`link: BindingLink`; variants of their own, so that a read by name
tests nothing for a link, each with its payload behind one `Rc`, a
`LinkedRef` or `LinkedAssign` marked `TraceThroughRc`), which the derived
trace reports through the same walk, so a closure's body, a continuation's
and the trampoline's step keep each linked record
(`expression_links_under_var_and_set`).

- **Tree-walker:** walk the expression tree, memoized per collection by
  `Rc::as_ptr` (an expression shared by many closures is walked once).
- **VM:** not needed — literals are lifted into the code's constants, which
  its descriptor holds and traces (§5.2). This asymmetry is one of the few places
  "tree-walker simple" vs "VM fast" shows up in v1.

### 4.5 Sweep

**Pairs are swept lazily, in the blocks** (5b.5, #1054). Nothing in this
section's sweep touches them, and there is no pair free list. A major
marks a pair by writing its granule's metadata byte with the epoch (and
`END`); the granules a major left unmarked become holes when the
allocator's lazy sweep reaches their block (`next_hole`,
`crates/patina-gc/src/space/sos.rs`), and their words stay as they were
until then. Two walks over every claimed block follow each major.
Classification reads each block's entry and files the empty and the
recyclable ones; then, before the next major flips the epoch, the catch-up
sweep clears the stale states of every block the lazy sweep has not
reached, so that the epoch, which cycles through three values, never
aliases a granule marked two majors ago.

**Both run after the pause, in slices** (5e.5, #1057; `PRD/GC_PRD.md`
§9.1). In the pause they made every collection after a dropped peak pay for
the peak's blocks (#616). A collection posts `SWEEP_PENDING`, and each poll
that does not collect runs one slice (`GcController::sweep_slice`,
`Spaces::sweep_slice`) until there is none left: on the VM in `poll_slow`,
and at a return, so that a long ascent does not take the cold path at each
one; on the tree-walker at the top of the trampoline.
- **A slice** reads at most 1,024 block entries, 32 MiB of heap, and a block
  whose 2 KiB of metadata it clears counts as 17 of them, so at most 61 are
  cleared.
- **It moves nothing and frees nothing a program can reach**, so it needs
  neither the driver nor depth 0: a poll beneath a `NoGcScope` runs it too.
- **Allocation does not wait for it.** The allocator goes on with the
  classification itself where it wants a block, and a large object finishes
  it before the heap grows (`Spaces::take_blocks`).
- **An early major finishes it**, in its pause and before the flip
  (`Spaces::begin_major`): the catch-up sweep must be through by then.
  `MarkStats::blocks_left` counts the entries it still had to read, 0 where
  the slices were through.

**Empty memory goes back to the system, in the last of those slices** (5e.5,
#1057; `PRD/GC_PRD.md` §7, "Decommit"; `Spaces::decommit`,
`BlockPool::decommit_run`). Until then the blocks of a dropped peak stayed
committed for good (#616).
- **When a block goes.** Once two majors running found it empty
  (`DECOMMIT_AFTER`; Q5 (a), the owner's ruling of 2026-12-25), so a program
  whose heap swings from one major to the next gives back nothing it is about
  to want. Each scan counts a major more in the block's entry; an allocation
  into the block starts the count again.
- **Less often where it went too soon** (`Returns`). A program whose cycles
  differ over more than two majors would give back and take again for ever:
  `io-string`, whose strings grow to 4 MiB and are dropped, did 1 MiB of it
  at each of 2,500 collections, for a fifth more instructions. So where the
  program takes a decommitted block within 8 majors of the last return, the
  next waits 2 majors more, then 4, to 64; a return that stands for 8 starts
  the count again. A peak dropped by such a program waits too, 64 majors at
  most.
- **What stays.** Empty blocks for what the program may allocate before the
  next collection, the installed threshold, and for the free reserve, 5% of
  L and that threshold together and 8 blocks at least
  (`Heap::empty_bytes_kept`). The large-object space's cached pages count
  among them. Under stress and zeal, whose thresholds count polls, the
  reserve alone, so that those lanes decommit; with the collector off,
  everything.
- **How much at once.** From the top of the heap down, a slice gives back one
  run of 128 blocks, 4 MiB, or 16 stretches of neighbours inside one that
  keeps other blocks: some 15 µs of system calls either way
  (`scripts/gc_probes/decommit.c`). A run wholly free goes with its metadata
  bytes; a block inside another run gives back its data pages alone.
- **Never in a pause**, which a check build asserts. A major that comes before
  the slices are through drops what is left of the decommit, and the scan
  after it finds the same blocks a major emptier.
- **A block given back** (`block_state::DECOMMITTED`, or `BARE` with its
  metadata gone) is still the heap's, reads as zero, and is taken once no
  block that holds memory is free, before the heap grows. A check build
  poisons it then, as it does a fresh block, and its stamps never went.
- **Large objects.** A dead run's pages go to the recycle cache (§6.4). The
  slices take blocks from it too, as many as it held at its smallest in the
  last cycle, which two majors found free, and only where the heap holds more
  empty blocks than it keeps. Giving back what a cycle left, whatever the
  heap held, sent `ctakdeep` to the pool and the system and back at each of
  its 2,500 collections, at 94,000 instructions each.
- **An idle collection's goes at once** (5e.6; §6): the whole sweep runs
  before the wait it came for, no part of it left to a poll, and a block goes
  though that major alone found it empty, and so do the large-object space's
  free pages (`Spaces::sweep_now`). What stays is the same, but that no
  block stays for the boost (§6): a program that grew to its peak and
  dropped it would hold half as much again for as long as it waits, 13.5 MiB
  where the bound is 9.7 (`peak-then-idle`). It counts neither
  as a return that went too soon nor as one that stood, and the paced return
  before it is judged no more, since what is taken again may be either's.
- **What it shows.** `committed-bytes` falls, `metadata-bytes` with it for a
  whole run, and `bytes-decommitted` counts every block given back. A list of
  2,000,000 vectors, dropped, left 92 MiB committed for good, and leaves
  8.8 MiB after the second collection (2026-12-25); the steady-state lane's
  three peak rows hold their SS2 since.

Check builds poison what the major freed and hold it in quarantine (§11
item 13).

A dead object owns nothing that a drop must release, so the sweep runs no
drop: a host payload (a specifier's environment, a tree-walker closure's or
capture's, #987–#992, a macro's body and relinks, #1026) drops in the drain
(§4.6). Until 5e.1 the object arena's sweep tombstoned each dead slot, which
dropped the `Rc`s its variant held. A tree-walker frame a macro holds
(its body's `definition_env` and `foreign_expansions`) dropped with the
body in the sweep until 4g.8 moved the body into the table (#1026): it was
the one tree-walker frame a sweep could still free, the exception
`PRD/GC_PRD.md` row 4f named (Q1 (a), the owner's ruling of 2026-12-04 on
#782), and it now drops with the macro's payload in the drain. §8 shows this is what makes cycle reclamation
work. A port object holds only the number of its entry in the heap's
`PortTable` (#785). A port whose drop does no I/O — a string, bytevector or
standard port — leaves the table in the sweep, as the sweep starts: each entry
keeps the word of the object that names it, and one pass over the table, while
the mark bits are complete, takes out the entries whose objects are unmarked
in one access and drops their `Rc<Port>`s after it
(`PortTable::take_dead_plain`, #818). The pass costs about 13 instructions an entry of the
table, live or free, so a collection pays for the ports a heap
holds rather than for the objects it frees: with 100,000 live string ports
a collection costs 11.85 M instructions against `main`'s 10.55 M before
#818, of which marking them is most. A file port's drop flushes and closes its file, so it is
finalized after the collection instead (§4.6): the pass leaves its entry to
the drain. A check build goes over the table once more at the sweep's end,
and asserts that the pass took out each dead plain port's entry and that the
collection queued each dead file port's (`PortTable::check_swept`, with
its positive control `a_check_build_refuses_a_dead_port_the_pass_left`).

The syntax tables are swept after the major, before anything is allocated:
the scope-set table frees every set no marked identifier carries (#788), and
the document tables every location entry, dropping a document slot left with
no entry (#791). The document tables then compact: the entries kept are
numbered again from 1, and one pass over the blocks' start bytes
(`MarkRegion::each_marked`, 5c.10) gives each identifier the major marked its
entry's new id. Only a sweep that moved an entry makes the
pass, so a collection after which nothing was read, expanded or evaluated
makes none (§9.1).

The namespaces' weak entries leave the same way, in a second pass right after
the ports' (#836): a parentless namespace's placeholders, and a host
namespace's read-through records over a parent placeholder, which no slot
holds and no derived trace marks (§4.7). A namespace that holds one keeps them
in its `PlaceholderStore`, and the heap lists the stores by `env_id` on its
`HandleTable` (`PlaceholderList`, never traced, holding no namespace, carried
across teardown). The pass takes out of each store every entry whose record's
pair is unmarked (`Heap::survives`, the collector's mark since 5b.5), while
the bits are complete and before anything allocates over the pairs the
major freed, gives back their counts and charges borrow-free
through each store's account before the account is settled, and drops their
names after the accesses (`PlaceholderList::take_dead`). It costs one access
over the list and one per store, a step an entry: the stores' lengths, and
over an empty list, as on every tree-walker heap and on a VM heap no unit
has linked a placeholder on, one access and no allocation. A check build then asserts, at the sweep's end
and beside the ports' check, that every entry left names a live pair in its
generation, and so does what it reaches, a placeholder's cell and a weak
read-through record's cell and parent, and that a placeholder is still one,
flagged and over `UNBOUND` (`PlaceholderList::check_swept`). Its positive
controls are a store entry over a pair a sweep freed
(`a_check_build_refuses_a_dead_placeholder_the_pass_left`); a bound entry
left in a store, a placeholder or a weak read-through record, which the
sweep's own call of the check refuses
(`placeholder_store::tests::a_check_build_refuses_a_bound_…`); and an entry
the pass kept over a cell or a parent that marks made by hand left unmarked,
as only a trace that missed one would, the freed pair named by the stale
word a major's free leaves (`heap::gc::tests::a_check_build_refuses_a_kept_…`).
The slots' one writer,
`Environment::append_slot`, refuses a flagged record in a check build too
(`a_check_build_refuses_a_placeholder_in_a_slot`).

A dead specifier's namespace is not traced, so the pass empties its store as
any other untraced namespace's, but the namespace drops in the drain, not the
sweep (#992): its store stays on the list, emptied, until then, and
`check_swept` walks it and passes, as it does a dead capture's namespace's.
The store's own charge, its buffer's room, leaves with the store, at the
drain; the namespace's `NamespaceCharge` can go before, at classification
(§4.6).

The scope-set table's sweep, `ScopeSetTable::sweep` (§9.9), frees every
entry whose bit in `MarkBits::scope_sets` is clear, which no marked identifier
carries and no marked macro object holds as its template scopes' set (#789).
Its set leaves the index and drops its spill, the free entries at the
end of the table are dropped, and the free list is made again from the rest,
lowest last, which interning reuses first. Id 0, the empty set, has its bit
set when the bitmap is made, so it is never freed, and teardown's sweep,
which marks nothing, leaves the table holding it alone. A free entry holds the
empty set, so a check build panics on reading one, as #621's checks do for a
freed slot (`a_check_build_refuses_a_free_scope_set`). The table then shrinks
any buffer that holds four times what it uses, and all of them once it holds
no set but the empty one, and gives back the external bytes it no longer
holds, before the sweep reads them to set L. Every collection is a major
today, so every collection recycles; from stage 7 a minor prunes young
entries only. `SetTable::sweep` does the same for the sets of syntax objects
(§9.11), whose binders were released before it.

*The passes run in §9.9's order since the switch* (5a.12c, #1053). The
ports', the placeholders' and the code store's passes are step 6's and step
8's, and run inside `MarkRegion`'s major, beside the payload table's prune and
before the registry's classification, step 7 (`CoreSteps`,
`heap/major.rs`); `Heap::sweep_after_epilogue` runs the rest. Until the
switch they ran inside `Heap::sweep`, after classification
(`queue_dead_finals`), which the tests keep as the reference: they touch
nothing in common, so the order was not observable (#818, #836, #788, #791).
The scope sets' and document tables' passes stay in the sweep: they are
judged by bitsets the marking fills, not by a word's liveness.

Sweep completion is the "collection happened" boundary: it resets the
allocation counter and clears any pending `(gc)` request.

**Use after free is detectable** in check builds (every debug build, and
release with `patina-core`'s `gc-check` feature; #621): an accessor and the
marker refuse a reference whose stamp is not its granule's, a freed object's
words read as poison, and a freed granule stays out of reuse for two majors
(§11 item 13). Until 5e.1 the arenas had stamps of their own, one per slot,
which these replaced kind by kind as the kinds moved.

### 4.6 Finalization after the collection (#785)

A file port's drop flushes and closes its file, and the writer that does it
may be a `FileSystem`'s other than the operating system's: a `MemoryFs`
writer commits its text. So a dead file port is not dropped inside the
collection, under the heap's mutable borrow, but finalized after it, before
Scheme resumes (`PRD/GC_PRD.md` §9.6, F2–F5). `heap/finalize.rs` holds the
`FinalRegistry`, behind `HeapTable` on the `HandleTable` beside the
`PortTable` and the `HostPayloadTable`, with two kinds, `FinalKind::Port`
and, since 4f.2, `FinalKind::HostPayload` (#987):

- **Registration.** `Heap::alloc_port` registers an open file port's object,
  by its word, with its `PortTable` entry's number, and marks the entry as
  the registry's. No other port registers.
- **Classification** (`Heap::queue_dead_finals`), in
  the major, after the marking, the ephemeron fixpoint
  and its break included, and before the sweep reuses the mark bits, timed
  as the sweep's (`PRD/GC_PRD.md` §9.9 step 7): an entry whose object is
  unmarked moves to the queue, so it is never classified again once its slot
  is reused. A check build asserts that the slot still holds that port.
- **The L rule, for every kind:** what a queued entry holds outside the
  spaces leaves the external bytes at classification, before the sweep
  settles L, so L, the next trigger and the record's `external` count
  nothing dead, as when the sweep dropped it. A queued port whose every `Rc`
  the queued entries hold (one each, counted per port, since a host can give
  one port two objects) gives up its `FilePortCharge` there
  (`Port::take_file_charge`), so `open-file-ports` and descriptor pressure
  count it closed from then, just before the drain closes it. A port another
  owner keeps (a host's `Rc`, or a live object's entry for the same port)
  keeps its charge, and stays open, until its last `Rc` drops; the standard
  ports, which the `Instance` keeps, are never registered. Host payloads
  take the same rule for a capture's own charge (#990): its object's payload
  bytes, which marking counts only while the object lives, so a dead one's
  is out of L before the sweep settles it (ruling 6 (iv) on #782); and a
  macro's body, whose external bytes its entry gives back when it is
  queued (#1026). And for
  a specifier's namespace (#992), by the ruling's own words: "A namespace
  payload gives up its NamespaceCharge at classification only when queued
  entries hold every Rc of its namespace." The count is per namespace,
  across the queued specifiers' and closures' entries, the `Rc`s an entry
  holds itself (`HostPayloadTable::last_holder_namespaces`); a capture's
  frame is reached through its `CpsContinuation`, uncounted, so a namespace
  a dead capture also holds keeps its charge until its drop (conservative).
  So, as conservatively, do three more the dead hold but the count does not
  see: one only queued closures hold, with no queued specifier's entry (the
  candidates come from specifier entries alone, so that a collection with
  dead closures and no dead specifier sorts nothing); the parent of a frame
  a queued closure holds, whose `Rc` the frame holds; and one a dead
  macro's `definition_env` or `foreign_expansions` also holds, reached
  through its queued payload's `CompiledMacro` and dropped in the drain
  (#1026; the sweep dropped it after the count before). Each still leaves exactly once, at its drop, before the finish
  settles L.
  The whole `NamespaceCharge` goes: its bytes, and the namespace with its
  records and cells from the heap's sums. The store of a namespace that
  holds placeholders keeps its own charge until it drops in the drain.
  `NamespaceCharge::give_up` is idempotent, a sentinel in its `charged`,
  so the namespace's drop, in the drain or at code release, gives nothing
  back a second time. The
  frames a dead closure or capture held leave L by the frame account's
  settlement after the sweep (#991, §6): marking never traced the payload, so
  did not count them. What a
  payload holds transitively is not: a namespace whose last holder was a
  dead capture or closure, with no dead specifier's entry beside it, gives
  its external charge back only when the drain drops the capture, after the
  sweep. It stays out of L because each collection
  entry drains before the backend's `GcController::finish_collection`,
  whose re-read (`settle_live_bytes`) takes it out; an entry that finished
  first would count it live and push the next collection out, #836's
  growth (#987).
- **Host payloads** (#987, #988, #990, #992, #1026). What a heap object
  holds in Rust that the spaces cannot lay out, a tree-walker capture's
  `Rc<CpsContinuation>`, a tree-walker closure's shape and frame, an
  environment specifier's environment, and a macro's compiled body and the
  relinks it carries (`MacroPayload`, behind one `Rc` so that the slot
  stays four words, 4g.8), is kept out of its slot, in the heap's `HostPayloadTable` (the frames they hold
  are the frame account's, not the table's charge: §6's frame
  account, #991)
  (`heap/host_payloads.rs`): a typed slab behind one `HeapTable`, each entry
  an internal enum inline with its owner's word (which carries the entry's
  queued flag in its lowest bit, which every object's tag sets, so the slot
  stays four words; 5a.0.7b, #1053, and 5c.5, #1055, which moved it from
  bit 47, a block address's), keyed by a
  `HostId`, one word in every build (T2-B (a) on #1053): a `u32` index and, in a check build, a
  29-bit generation, so a stale id panics, the two together a fixnum's payload, so that a block
  object's host field can hold the id itself (`HostId::to_word`, `from_word`; zero generation
  bits in a release build, where the id is still a word). The
  slab's capacity is charged as external bytes (`(gc-stats)`'s
  `host-payload-bytes`, the part of `external-bytes` that is the slab's),
  and given back as it shrinks, once per collection, below a quarter of the
  room it keeps: room for the larger of what it holds and what the last
  interval spanned (#990). It keeps that room for the syntax tables' reason
  below: on the tree-walker every `let` makes a closure, and a slab cut to
  its survivors after each drain regrew through every doubling in the next
  interval, about 1 MB of growth a collection in a debug build counted as
  allocated and never reclaimed. A burst's room goes back at the collection
  after it. A registration takes the lowest free slot, so survivors stay at
  the slab's bottom and the top a burst left is truncated, and a collection
  whose interval registered nothing keeps no more than the slab's span, its
  slots up to the highest one held (#1015): after two `(gc)`s its charge
  follows that span, where before it read anywhere from one to four times
  it, by the intervals before, and moved the steady-state lane's readings
  by a capacity step. No entry moves, so a survivor registered while no
  lower slot was free still sets the span. A macro entry also charges its
  body as external bytes, measured once when its payload is made
  (`CompiledMacro::heap_bytes`: the rules' pattern and template trees, the
  pattern variables' tables, the scope sets and the tables of names, each
  at capacity), from its registration until classification queues it,
  when it gives them back, before the sweep settles L (#1026; Q4 (a), the
  owner's ruling of 2026-12-04); they are part of `external-bytes` and not
  of `host-payload-bytes`. The owners are in the blocks since 5c.5 (#1055),
  a macro since 5c.10. An owner names its
  entry in its layout's host field, and a major's marker, once its own stack
  is empty, hands the field's id to `CorePayloads` (`heap/major.rs`),
  which traces the entry, each once a major. A code descriptor's host field
  names an entry of the code store in the same way, so the store's ids carry
  a bit that says so (`CODE_ID`), and the marker, which keeps one bit per
  index it has traced, is handed the two tables' ids interleaved. The
  reference walks report the id (`SlotVisitor::host`) to `trace_host`; both trace what the entry holds by
  `trace_payload`, one arm per kind. The read
  clones the payload's `Rc`s out (a capture's one, a closure's two, a
  specifier's one, a macro's one) under one short unguarded access
  (`HostPayloadTable::clone_out`) and traces them with the table closed, in
  `drain`, which the mark phase runs in every ephemeron round, so payloads
  are inside the one fixpoint (`PRD/GC_PRD.md` §9.5). That read takes any
  kind, so a check build holds an entry to its owner instead. Where a walk
  reports the id, the entry's recorded owner must be the object being
  traced (`HostPayloadTable::check_owner`). A major's marker has the id and
  not the object, so it is held to two facts: as many handles were marked as
  payloads traced, and at the prune, an entry's owner is live just where the
  entry was traced (`CorePayloads::prune`). An object naming another's entry
  breaks one or the other: both live, the first
  (`heap::host_payloads::tests::a_check_build_refuses_a_payload_reported_by_another_object`);
  the owner dead, the second (`a_check_build_refuses_a_payload_left_unqueued`,
  and the closures' and specifiers' of the same name). Classification reads the table's
  own list by its owners' mark bits, queues the dead entries there and as
  `FinalKind::HostPayload` here, and moves and drops nothing; nothing
  registers a payload with the registry.
  The sweep that frees an owner drops nothing of its payload.
- **The drain** (`finalize_after_collection`) is one out-of-line function
  that both collection entries call once a collection ran and `with_roots`
  has returned with the heap's borrow: `GcController::safe_point` (the VM's
  `poll_slow` and `collect_if_pending`, the tree-walker's `maybe_collect`
  and `collect_if_pending`) and `GcController::collect_at_call` (`(gc)`, an
  open or a `load` retried after `EMFILE`, each loader's
  `collect_for_loader`). It takes the queued entries out of the registry in
  id order, then their ports out of the `PortTable` and their payloads out
  of the `HostPayloadTable`, never one access inside another (#687), and
  drops both, in `(id, kind)` order, with no access open and no heap borrow
  held: a file whose `Rc` was the last flushes and closes, a flush error
  ignored, and a `MemoryFs` writer commits; a payload's drop reaches
  `drop_deep`, a namespace's charge and the placeholder list's own table.
  It drops; it never calls `Port::close`, which would close a port another
  owner still holds: only the last `Rc`'s drop closes the file. So an open,
  a `load` or a library read retried after a collection finds the dead
  ports' descriptors closed.
- **F4, asserted.** An `AssertNoGc` is open over the drain, and a check build
  asserts that the heap allocated nothing across it (`finalizing`), each
  with a positive control in `heap::gc::tests::protocol`. What it guarantees
  is narrower than "nothing is borrowed": no heap borrow and no table access
  is open, but the machine's run is still on the stack (the VM's state is
  borrowed and its driver taken; the tree-walker's trampoline holds its
  own), so a writer, and later a host payload's finalizer, must not call
  back into the interpreter.
- **Its time** is the collection's: it is added to the record's `after`
  (§6.2), counted in the pause and the MMU, so moving the flush out of the
  sweep moved time between columns and hid none. The census's
  `sweep_ns_per_slot` falls on I/O workloads for that reason alone.
- **The order, since the switch** (5a.12c, #1053). Code release is decided
  at step 8, inside `MarkRegion`'s major, where the dead descriptors'
  entries leave the code store for its pending list (`CoreSteps`); only the
  bodies' drop waits for the VM, which drains the list once the entry
  returns (`VmState::after_collection`, then `absorb_dead_code`), after the
  finalization drain (the owner's ruling of 2026-12-16 on #1141). Until the
  switch the release itself ran there, after the drain, against GC_PRD
  §9.9's step 8 before the finalizers. The two share one
  thing since #992, a namespace a dead specifier's entry and a released
  unit's link table both hold, and its charge leaves once in either order:
  the give-up is idempotent, so whichever drops the last `Rc` gives it back,
  and if the unit was released before the collection, classification gave
  it up already; either way before the finish settles L.
- **Teardown** (`heap::teardown`, §8) queues every entry and every host
  payload under the heap's borrow, so that none names a slot it frees, and
  drains them once the borrow is released (F5); the drained slab gives its
  whole charge back. A second teardown finds every list empty and finalizes
  nothing.
- **A collection that never drains**, as core's tests' through a `&mut Heap`,
  leaves its queue to the next drain or to teardown; those tests drain with
  `Heap::finalize_queued`.
- **Exit** (`PRD/GC_PRD.md` §9.6 F1, #786). The CLI ends with
  `std::process::exit`, which runs no destructor, so `end_process`
  (`patina-runtime`'s `exit_status`) first writes out what the program left
  in the file ports it never closed (`port::flush_open_output_files`, #343).
  Every heap registers its `PortTable` once, as it is made
  (`Heap::with_capacity`), in a `thread_local!` list that holds each table
  weakly (`heap/port_table.rs`'s `PORT_TABLES`); opening a file touches no
  thread-local. A dropped heap's entry stops upgrading, and registration
  prunes such entries once the list reaches 16, then twice the entries
  left, so the list follows the live heaps at an amortized constant cost
  per heap made. Exit reaches each live table through its own `Rc`, never
  through a heap, since it runs from inside a running program as well as
  after one; no table access spans Scheme, so it never meets an open one.
  In one access per table it takes the registry's output entries, the
  queued ones included until the drain frees them, and it writes each port
  out after the accesses, once, in the order the ports were opened, across
  heaps, as chibi does: a table's order is not that order once a freed
  entry is reused, so each file port takes a number as it opens
  (`FilePortData::opened`). A table lets go of an open file port only at
  the drain, and the port closes then unless a host holds it, past its
  object or its interpreter: no table reaches it, and the host cannot write
  it out when the program it runs calls `exit`, which ends the process
  inside the evaluation. So the drain notes such a port in the registry,
  weakly (`port_table::note_released`), in a list pruned of repeats as well
  as of the dead, since a host may give one port to many heaps, and exit
  writes it out with the rest. A heap torn down at its thread's exit, from
  a thread-local's destructor, can find the registry destroyed already, and
  notes nothing then: no exit can write the port out, and it flushes when
  its last owner drops it. A port a host opens and never gives an object belongs to no heap,
  and is the host's to write out. **A limit until stage 9:** the list is per thread
  (decision 3 on #782), so exit writes out the exiting thread's heaps alone,
  and an interpreter on another thread loses what it left in its open file
  ports. The `threaded` build widens the list to the process; until then
  `PRD/GC_PRD.md` §18.2 rule 1 records it as an exception.

The young and old lists came with 5a (`patina_gc::finalize`); `queue` comes
with its first caller, a terminated thread (stage 9).
GC-time flushing is observable, and matches chibi and Gauche, so the tests
that pin it stay out of the byte-identical differential lane.

### 4.7 Binding records and cells (#834)

A namespace's binding is a **record** over a **cell**, as `PRD/GC_PRD.md`
§11.6's variant R has it (`crates/patina-core/src/binding_record.rs`). A cell
is a binding's location: its value, and its owner, the
fixnum `env_id << 4` of the namespace whose cell it is, or 0 for a free
cell. A record is a namespace's hold on a location: its cell, and its
flags, the fixnum 0 on every record in a slot or a
scoped entry, or `RELIED_ON` once code is compiled that takes the name to hold
a built-in and does not read it (#1482), `PLACEHOLDER` on a placeholder, which is in neither, and
`BY_NAME` on the heap's one by-name record, which is in no namespace (#836,
below). A host namespace's read-through record (below) names its parent's
record too.

Each is a 32 B object of the non-moving space since 5c.8 (#1055;
`crates/patina-core/src/heap/block_records.rs`), allocated old and never
moved. Until then each was a two-word pair, the home stage 4b's spike chose,
(a′), in the pair arena and from 5b.5 in the small-object space.

| | word 0 | word 1 | word 2 | word 3 |
|---|---|---|---|---|
| cell | header | value, or `UNBOUND` | the keyword, or `#f` | owner |
| record | header | cell | the parent's record, or fixnum 0 | flags |

A name that is a keyword has its macro, or the marker of its form, in the third
word of its cell, and no value in the second (#1624). So code that reads or
assigns a variable, compiled before the name became a keyword, finds no value by
the one test that it makes for an unbound name, and its cold path tells the two
apart. `BindingCell::variable` is that read, and `BindingCell::value` the
expander's, which answers the keyword.

`PRD/GC_PRD.md` §6 gives each a word for its name's symbol. Nothing would read
one, and filling it would intern a name at every define and import, so a
cell's is the keyword's and a record's holds the parent, which keeps the flags
a fixnum in every record. The word a linked read takes is the one after the
header in both, so `Regions::granule_slots_of` reaches it with one range
check. A release build checks no more, and reads no header: only
`binding_record.rs` makes the words that reach an accessor. A check build
also refuses a stale stamp and another kind's header
(`a_cell_read_as_a_record_is_refused_in_a_check_build`).

- **Where they live.** In a namespace of either kind, a parentless one or
  a host namespace (#835), the word in each slot of `Bindings`, and in each
  of its scoped entries, is a record (the owner's ruling D1 of 2026-11-06
  on #834). Slots stay append-only and a record never leaves its
  slot: a `define` over the namespace's own binding stores into its cell, a
  `define` over an import makes a cell and re-points the record at it, and
  an import inserts a record over the exporter's cell or re-points the
  name's record at it. A cell of the namespace's own imported under another
  name is copied by `define`'s rules, so no two names of one namespace
  share a cell the namespace owns, and each own cell has exactly one record.
  So the record a VM unit's link table links for a name stays the name's
  record for the namespace's life, whatever is defined or imported later
  (#836). Two names may share an imported cell: one export imported under
  two names is a second record over the same cell. (An import alias, early
  binding's second record over an import's cell, was another until 4b.10
  linked the import's record instead, #837.) A frame holds no record: its own
  bindings are values, and an import is the frame-only marker
  `TaggedValue::IMPORTED` in its slot, with the cell beside it in
  `RareTables::frame_imports` (D5/D6), so installing one allocates nothing
  and takes no borrow of the heap.
- **Read-through records (#835).** A host namespace's parent is the global
  namespace, and every name it does not bind resolves there. For code the
  VM compiles in it, `Environment::link_record`, which the unit's link table
  calls when the unit loads (#836), gives such a name a record of the
  host's: its parent word the global namespace's
  record for the name, and its cell the host namespace's one
  cell holding `TaggedValue::UNBOUND`, so a read that forgot to read
  through answers that marker, never a stale value. A read resolves through
  the parent's record (`Record::resolved_cell`), so the global namespace's
  later define or import is seen, and a check build refuses one read as a
  record of its own (`Record::cell`). The records are kept in
  `RareTables::read_through`, at most one per name the global namespace
  binds in a slot, and never in a slot, so `local_slot` and its callers see
  none (`a_read_through_record_is_no_own_binding`). A define or an import
  of the name in the host namespace adopts its record: the record moves
  into a fresh slot, keeping its word, re-pointed at the new cell or the
  exporter's, flags 0, and the global namespace's record is left alone.
  For a name the global namespace does not bind, `link_record` makes the
  global namespace's placeholder (below) and a read-through record over it,
  which is weak (R7, #836): it is kept in the host namespace's placeholder
  store, not in `RareTables::read_through`, though it names the same
  `unbound` cell. A link of the name once the global namespace binds it
  promotes it into `read_through`, and a define or an import in the host
  namespace adopts it from either, so a name has one read-through record
  across the two. Only `link_record` makes one, as a unit compiled in the
  host namespace is linked at load; the tree-walker makes none.
- **Placeholders (#836).** For a name a parentless namespace does not bind,
  `link_record` makes a placeholder: a record flagged `PLACEHOLDER` over a
  cell of the namespace's own holding `TaggedValue::UNBOUND`, the same one
  each time, kept in the namespace's `PlaceholderStore`
  (`RareTables::placeholders`, `crates/patina-core/src/placeholder_store.rs`)
  and never in a slot, so the slots stay append-only (D1) and nothing that
  reads them sees one. A name the namespace reaches by a visible scoped
  definition (or by a macro-expansion alias, until #837's second PR
  deleted them) gets none, and is read by name. A define or an import of
  the name adopts it as a read-through record is adopted: re-pointed at the
  fresh cell or the exporter's and its flag cleared, in one funnel
  (`Heap::adopt_record`), and moved into a fresh slot with its word, so code
  that linked it reads the binding from then on; its own `UNBOUND` cell is
  garbage. A scoped definition of the name leaves it in place, and a read by
  name finds the scoped binding, as today. A check build
  asserts that no slot is given a flagged or read-through record, at the
  slots' one writer (`Environment::append_slot`). The placement, a store per
  namespace with a list per heap rather than the slots themselves, is P2, the
  owner's ruling (a) of 2026-11-08 on #836's question 4. The VM makes one
  when it links a unit, at load, that reads, stores or defines a name its
  namespace does not bind (`VmState::load_unit`), a top-level `define` of a
  name not yet bound among them, whose placeholder the definition then
  adopts. The tree-walker makes none.
- **The by-name record (#836).** A name the namespace reaches by a visible
  scoped definition is read by name (as one it reached by a macro-expansion
  alias was, until #837's second PR deleted the alias; the record outlives
  that stack, #837's D5, #892), and a link table links the heap's by-name
  record for it (`Heap::by_name_record`): one flagged `BY_NAME`
  over a free cell that holds `UNBOUND` for good, made once a heap, the
  first time a link needs it, and rooted in `HandleTable.by_name` (§5.3).
  So every linked entry is a record, and the hot read's `UNBOUND` test sends
  it to the cold read, which reads the name. It is in no slot or store, is
  never adopted, and no count includes it.
- **Exports are cells.** `Library.exports` maps each name to the cell its
  binding named when the library was built, resolved one hop to the owning
  cell, so a re-export is the defining library's cell; `import_into` makes
  the importing name a record over it. The loaders take each cell with
  `Environment::cell_of` (`cells` for the tree-walker's export of a
  Rust-built library). An export with no binding behind it,
  `Library::export_value`, is a free cell, and so is the location the
  desugarer gives a declaration (#463, `Cx::new_declaration_cell`), which
  every view of the declaration imports.
- **Macro-introduced definitions.** Held weakly on both backends since 5c.9
  (#1055, §9.10). On the VM the record is `IntroducedGlobals`'
  (`patina-core/src/introduced.rs`), by the renamed global's name, beside the
  identities that lead to it and in no slot, since a slot is a namespace's
  for good and one of these is not; it is a placeholder, made there when
  the defining code links it, until the global's `Define` runs. Until 5c.9
  it was the one in the renamed global's slot (D8). On the tree-walker it is
  the scoped entry's word; `ScopedBinding::weak` is set for every entry a
  namespace holds that only scopes reach, on either backend, a keyword that a
  macro introduced (#1448) and a splicing `let-syntax`'s among them. The scope
  that introduced it is
  the identity's largest, derived and stored nowhere
  (`ScopeSet::introducing_scope`, D9), and `Environment::introduced_records`
  answers both backends' records, raw, for the tests.
- **Reads and writes.** Only core makes or reads either: `Record` never
  leaves the crate, and `BindingCell` is a token outside it, which a crate
  can only hand back (`Library::export_cell`, `NamespaceView::import_cell`,
  `Cx::import_cell_in_frame`). Every read path of `Environment` dereferences
  a record, so a program never sees one as a value
  (`record_read_tests::no_namespace_read_answers_a_record`, with an
  `Interpreter` half in `host_environments.rs`), and a read by name makes no
  record on either backend (`a_read_makes_no_record`): in a host namespace a
  read of a name only the global namespace binds walks to it by name and
  makes no read-through record (`a_read_makes_no_read_through_record`). A
  compiled reference is linked at load instead: on the VM a unit that reads
  a name nothing binds links one placeholder for it, which goes with the
  code (the same test), and a miss makes nothing more. A
  namespace's read takes the heap's shared borrow at its step and follows
  record → cell → value; a frame's own read is one compare with the marker.
  A record and its cell are made under one borrow of the heap, which a
  collection needs whole, and allocation never collects (§6), so the cell held in a local between
  the two allocations needs no root.
- **Trace.** The collector marks record → cell → value, and a read-through
  record's parent, by the two kinds' layouts, with no trace code of its own
  (`a_record_keeps_its_cell_its_parent_and_their_values`), on the marker's
  short path for a plain kind (§4.5). `Environment`'s derived trace
  reports each slot's word and each scoped entry's, pinned, each cell in
  `frame_imports`, and a host namespace's read-through table
  (`RareTables::read_through`): its `unbound` cell and each read-through
  record, and through the record the parent's; it skips the placeholder
  store, whose entries are weak (#836); `Library`'s reports each export's
  cell, and a `LinkTable`'s each linked entry and the namespace it was
  linked in (`link_table_fields`), which the collector traces from the
  unit's code descriptors, once a collection, through each one's code
  store entry (`CorePayloads::trace` since 5c.3, #943, §5.2's "Code
  descriptors"); the store roots nothing. A pinned entry (#837), which pass 5
  presets with the record a linked operand names
  (`LinkTable::with_links`), is an entry like the rest, kept by the same
  trace once its unit is loaded (the trace itself covers it before the
  table is linked:
  `a_pinned_entry_keeps_its_record_before_the_table_is_linked`, which
  traces the table directly); until `load_unit` nothing traces the table,
  and its form's pool roots the record: a reader of an unloaded table
  keeps the pool alive while it reads, as
  `VmBackend::compile_for_inspection`'s answer does by lending its code
  and never handing it out. The record is a namespace's slot or scoped
  entry record, or E1's fresh record over a frame's import's cell, in no
  slot. `link_in` skips it and the cold paths never read or write it by
  name, and a check build's `link_in` refuses a pinned placeholder,
  read-through record or by-name record. The sentinels are
  `gc_edge_tests::environment_edges` (a frame's import),
  `gc_edge_tests::read_through_edges` (a host namespace's read-through
  table),
  `a_namespace_record_keeps_its_cell_and_value` (a slot's and a scoped
  entry's), `a_cell_only_an_importer_holds_outlives_its_exporter` and
  `library.rs`'s `library_exports_and_environment`.
- **Liveness.** A record in a slot or a scoped entry, and a host
  namespace's strong read-through record, is held by its namespace, so a
  namespace's records die with it, a host namespace's read-through records
  and their `unbound` cell included (SD3,
  `a_read_through_record_dies_with_its_host_namespace`); a VM unit's link
  table, traced, marks the records it links as well, and keeps its
  namespace (§5.2, §8). Code that links a record keeps it past its
  namespace's life (#837): a pinned link-table entry, or a linked
  `CpsExpr` node, of code expanded before a library was redefined keeps the
  old library's record and cell, and records and cells are freed only by
  the sweep, never by a namespace's drop
  (`an_early_link_keeps_the_old_library_binding_across_a_redefinition`).
  Such a record or cell is no longer counted (§6). Placeholders and
  weak read-through records are weak (R1, R7, #836): no slot holds them and
  no derived trace marks them, so one lives while a traced link table names
  it, and the sweep's pass drops it once none does (§4.5); a weak record
  that is marked marks its parent placeholder through its parent word. Every entry
  the trace skips is one the pass may drop (Rule 1): a placeholder leaves
  its store whenever it is bound, and a check build asserts that every
  placeholder left after a sweep still holds `UNBOUND`. One departure from
  SD3, which the owner's ruling (a) of 2026-11-08 on #836's question 11
  accepts: a weak read-through record whose parent placeholder was bound
  since stays weak until its name is linked again, so the pass may drop it
  while nothing links it. Nothing observes that, since only a link reaches
  one and `link_record` makes or promotes one when asked. A cell lives
  while a record, an export or a frame's import names it: an importer keeps
  the exporter's cell, and nothing keeps the exporter's namespace for it
  (`an_importer_holds_the_cell_and_not_the_library`), which is what releases
  a replaced library's namespace where nothing else holds it
  (`gc_namespace_bytes.rs`'s `a_replaced_library_with_a_procedure_is_released`;
  §8 lists every holder of a replaced namespace, #838).
  Three holders keep a cell's word outside the roots, unbranded. A
  `Library` clone's copies of the registry's words are sound only while the
  registry entry or a record keeps the cell. The desugarer's declaration
  cells are free cells nothing roots: they are sound because nothing
  collects beneath the context that desugars the form, which made them and
  drops them with it. `BindingLocation::Cell`, the cell's word as an
  identity within one form's desugaring, is sound on the same ground, since
  it may name a declaration cell. So a change that lets desugaring collect
  mid-form must first root these.
- **The stale check (#621).** Every read and write goes through
  `Heap::car`, `cdr`, `store_cell` or `set_record_cell`, each of which
  checks the pair's generation, so a freed record or cell panics with
  "use-after-free" in a debug or `gc-check` build
  (`gc_edge_tests::a_freed_record_is_refused_in_a_check_build`).
- **Census sites (#651).** Every store into a cell is logged at its
  caller's site with the cell as holder, since the cell may be old and the
  value young (`Heap::store_cell` takes the site, not an `Option` of one):
  `EnvDefine` for a `define` over the namespace's own binding, by name or
  at a scope set it already holds, and `EnvSetSlot` and `EnvSetScoped` for
  an assignment, a scoped entry's included (`gc_census.rs`'s
  `a_store_into_an_introduced_definition_names_its_cell`) and a linked
  one's, on either backend (`a_linked_assignment_names_its_records_cell`,
  #837). A by-name
  definition's first value initialises a fresh cell and is logged at
  `EnvDefine` with no holder, one `EnvDefine` per by-name `define` (the
  tree-walker's `TwContinuationDefine` relies on the same rule for a
  frame's `bind`, which logs one `EnvDefine` with no holder); a scoped
  definition's fresh cell is initialised unlogged, as its entry was before
  the records. A record's re-point is logged at `EnvRecordRepoint` with the
  record as holder: the record may be old and the cell young, an
  old-to-young edge stage 7's barrier must see (`gc_census.rs`'s
  `a_record_repoint_is_logged_with_a_heap_holder`). A host namespace's
  adoption of a read-through record logs both of the record's words there:
  the cell, then the flags fixnum that replaces the parent's record (#835);
  an adoption of a placeholder logs the same two, the flags fixnum clearing
  its flag, and a define's value initialises its fresh cell with no holder,
  as any by-name definition's first value does (#836).
- **The identity condition.** A key that is a record's or a cell's word
  less a check build's stamp (`Record::key`) is the swept object's key in
  every build once its slot is reused, so a holder of keys keeps every
  object it keys live while it holds the key (the owner's rulings of
  2026-11-03 on #782). Since 4b.10 the holders are one compilation's maps
  (`OperandKey::Record` and `OperandKey::Relinked`, in `primitive_calls`
  and pass 5), whose pool roots
  every record they key for the maps' whole life, and which die before it
  (#837's W11). `RareTables::import_aliases`, which keyed imported cells
  and dropped a key as its alias's record was re-pointed (`forget_alias`),
  went with early binding's aliases, and with it the condition's tests.

What a namespace holds is counted by the `namespaces`, `binding-records` and
`cells` keys (§6). Records and cells are charged in L, 32 bytes each,
never by `NamespaceCharge`. A namespace's placeholder store counts its
entries in the same `binding-records` and `cells` sums, a placeholder and its
cell or a weak read-through record, and charges its own buffer and names,
apart from `NamespaceCharge`, until each entry is dropped or adopted (#836).

### 4.8 The write barrier, behind a switch (stage 7a, #1492)

A collection of the young objects alone would have to know which old objects
were given a reference to a young one. The write barrier keeps that list.
**No heap collects young objects yet, and no shipped heap has the barrier.**
It was built first to measure what it costs, since every store pays for it.

- **The switch.** `HeapConfig::generational(true)`, or
  `PATINA_GC_GENERATIONAL=1` for a testing lane; both hidden. A heap keeps its
  choice for life. The tree-walker's heap never has it (`PRD/GC_PRD.md`
  §11.4), and the compiled tier makes no code on a heap that does: `gc_attrs`
  answers `BarrierKind::GranuleLog`, which `translate::suits` refuses.
- **Old and armed.** An object that a major marked is old. Marking it sets
  `LOG` in the metadata byte of each of its granules, in the same write as the
  mark (`Spaces::mark_span`), or over the whole of a large object that holds
  references (`Spaces::arm`). An object made since then has no `LOG` bit, so a
  store into it falls through.
- **The store.** Every write of a value into an object that is already made
  goes through `Heap::store_word`, beneath the funnel's slots (§10 of the
  PRD). Where the value is a reference and the heap is generational, it reads
  the slot's metadata byte; where the granule is armed, it puts the granule in
  the carrier's log and disarms it (`patina-gc/src/space/log.rs`). So a
  granule is logged once between two majors. Not through it: the initializing
  stores of an object being made, words that are always fixnums, and the
  collector's own writes.
- **The log** holds 128 K granules. Past that it is dropped until the next
  major, which starts it again and arms what it marks.
- **How a missed store is found.** On a generational heap the verifier
  (§11 item 7) also checks, before each collection, that every young object an
  old one holds is in a logged granule. The zeal lane runs the control suite
  so on the VM, and `heap/verify.rs`'s
  `every_store_into_an_old_object_is_logged` has a row for each kind of store:
  a new one joins it.
- **What it doesn't see**, for the collection of young objects to take as
  roots: what a structure outside the objects holds (a code descriptor's link
  table, a host payload, the scope-set and document tables), and an object
  made in the non-moving space, which is not armed before its first major.

**The cost** ([K2](../PRD/GC_PRD.md#k2), 2026-12-28, instructions against
`main`, five interleaved rounds on an M4 Pro):

| Programs | Barrier on | Built in, off |
|---|---|---|
| The 6 barrier programs | +0.86% | +0.24% |
| The 20 GC programs | +0.49% | +0.20% |
| The 36 R7RS programs | +0.44% | +0.15% |

The most with it on: `fft` 3.7% and `paraffins` 3.5%, `gcold` 2.0%, and
`barrier-queue` 1.8%. It is under K2's bet of 1%, so the barrier stays a log
of granules and the card table is not needed. The first version cost `gcold`
13% and `queue3` 6%, all in arming at each major; marking now writes both bits
at once.

---

## 5. Root Inventory

This section is the checklist implementations must satisfy. Every entry was
verified against the source on 2026-07-31. Missing any "yes" row is a
use-after-free.

### 5.1 Tree-walker

The evaluator itself holds almost nothing: `Evaluator`
(`crates/patina-tree-walker/src/eval/mod.rs`) has `global_env` and the
registries; `CpsEvaluator` is a stateless borrow. **The live machine state is
the `current_step: StepResult` local** in `eval_in_env`'s trampoline loop
(`eval/cps_eval/mod.rs`).

| Root | Location | Notes |
|------|----------|-------|
| `current_step: StepResult` | Rust local in the trampoline loop | Carries value/proc/args, env, the value delivered to a continuation that the next step binds (#680), `ContEnv` continuation chain, `prompt_stack`, `dynamic_winds`, `exception_handlers` (`eval/cps_eval/types.rs`). Passed to `collect` as a transient root at the safe point. |
| Linked `CpsExpr` nodes' records | every `CpsExpr` a step, a closure or a continuation holds | Since #837 a reference or assignment the desugarer linked is a `LinkedVar` or `LinkedSet`, whose payload behind an `Rc` (a `LinkedRef` or `LinkedAssign`, `TraceThroughRc`) carries the binding record it reads or writes (`link`), reported by `CpsExpr`'s derived trace through `walks::expr_literals`, as a literal is (§4.4); the tree-walker's one holder of records outside a namespace, beside the VM's pinned link-table entries (§4.7) |
| `ContValue` chain | inside `StepResult` | A chain of `SharedCont`, an `Rc` whose drop grows the stack (#769); variants embed `TaggedValue`s; its trace is derived (`patina_core::ContValue`) |
| `Evaluator.global_env` | `eval/mod.rs` | `env` |
| `LibraryRegistry` | `eval/mod.rs` | §5.3 |
| `Evaluator.pending_escape` | `eval/mod.rs` | Holds `(TaggedValue, Rc<CpsContinuation>)` between set and take — a genuine hidden root, traced by the evaluator's provider. The thread-local `PENDING_ESCAPE` until #682 |
| `Evaluator.abandoned_winds` | `eval/mod.rs` | The wind records open where an error was raised that nothing handled, or where a primitive panicked (#1459), between there and the run that runs their after thunks, a primitive's callback (#1608) or the outermost one (#776): the error is on its way out as a Rust `Err`, and nothing else holds them. Traced by the evaluator's provider, pinned by `every_evaluator_root_is_traced` |
| Suspended outer `StepResult`s in nested trampolines | `run_trampoline` (`eval/cps_eval/mod.rs`), entered by `apply_from_direct_with` and `ApplyContext::eval_expr` | **Not rooted** — handled by deferral (§7), not by tracing. Since 2026-09-01 only Rust-primitive callbacks and parameter converters run there, and since #1503 only what a host's primitive asks for; a continuation jump's wind thunks are ordinary steps (`ContValue::Jump`) and are traced like any other |
| A datum's labels (`Labels<'gc>`) | `crates/patina-frontend/src/parser/mod.rs` | Live only while `Parser::parse` reads one outermost datum, and branded with its context (#704): they bind `Value<'gc>`s and cannot outlive the `Cx` the read works through, beneath which nothing collects. The parser itself holds no value between reads |
| Macro-expansion `MatchEnv` / `Matcher` / `Expander` state | `crates/patina-core/src/pvref.rs` etc. | Live only during expansion, and branded with its context (#704): a `MatchEnv<'gc>` binds `Value<'gc>`s, and it, the matcher and the expander cannot outlive the `Cx` they work through, beneath which nothing collects |

### 5.2 VM

Everything hangs off `VmState` (`crates/patina-vm/src/runtime/vm_state.rs`).
Its `RootProvider` implementation, an `unsafe impl RootProvider<CoreModel>`
taking the pass since 5a.3 (#1053), lives in the child module
`runtime/vm_state/gc_roots.rs`, which until 4e.5 (#945) was also the only
production code outside the storage implementation allowed to prune its
private weak stores, the continuation tables. The dynamic
collections are owned by `ExecutionState`: the register stack, which holds
the frames and their registers in one buffer of words since #908, a
reservation of address space that never moves since its 7c
(`VM_RUNTIME.md` §2.1), the prompt and wind stacks, and the handlers' chain. The
inventory below names a frame's parts as its view does (`CallFrame`).

| Field | Root? | Notes |
|-------|-------|-------|
| the stack's registers | **yes** | Slots (`Cell`s, #682), reported by the walk of the frames (`gc_roots::trace_frames`, #906), which `trace_roots` runs after the derived trace, whose `ExecutionState` skips the register stack for it: for each frame, top first, the registers the per-PC compiler map at its pc keeps, a run at a time, and every other register of its window, one nothing reads again (#423, #1410), overwritten as the walk passes it ("Register retirement" below). Every word lies in a frame (`PRD/GC_PRD.md` §11.1, invariant 1; #714): a frame is its header and its window, the walk goes from one frame to the next by the distance its header records, and a debug build first checks that the frames tile the buffer (`FrameStack::assert_frames_tile`). A push fills each register no argument or operand writes, a reused window's too. Until #908 the registers were a vector of their own, and the walk reported a register it found outside every window with the rest. Until #714 two words lay outside, rooted by the whole-vector trace of the time and left alone by retirement, which read only windows: the window a finished wind step left behind (`finish_wind_step`) and `run_apply_proc`'s scratch slot past the caller's window |
| a frame's `closure` | **yes** | A slot, the word of the frame's header below its first register, reported by the walk as the registers are (#908; by the frame's own derived trace while frames were a vector): the frame's VM closure, a `0101` word in the blocks since 5c.4, or the immediate `CallFrame::NO_CLOSURE` (`types/mod.rs`). A bare `Option<ObjectIndex>` with a visitor method of its own until #683 |
| a frame's `code`, `running` | **yes** (#942) | Slots. Each frame's header holds its code's descriptor (a `T_CODE` object, "Code descriptors" below) as its `code` word, which the walk reports where it lives, for every frame (#908 made the header; until #942 the word was an address the walk read as a fixnum); and `RunningCode` (`execution_state.rs`) holds the descriptor of the code the dispatch loop's cache reads, written where the cache changes and put back when a nested loop ends,
from a Rust local the nested loop keeps: beneath a nested loop with no
driver nothing collects, and beneath the one nested loop that may, a load
stub's lent load (#948), that word is always the load stub's descriptor,
which `VmState::resume_codes` roots for the machine's life (asserted in a
check build at the lend and at the loop). The walk reads each frame's register maps from its descriptor's body in the heap being marked, through the visitor's typed `heap()` (`SlotVisitor<CoreModel>`, whose model's `Heap` is core's, Q1 (d) on #1053; #943), as a raw pointer that rests on the visitor contract's third clause (§4.1). The descriptor's trace marks its constants and its unit's link table, once a collection (#943); until 4e.3 the table was traced by code id, in a round of the fixpoint of its own, and a side vector of the frames' code beside the register stack reported each run's id. The code store never traces a table (#836). `load_unit` links each unit's table in the namespace the unit was compiled in, before any read goes through it, so a table traced marks the records its unit links, and with them the placeholders and weak read-through records nothing else marks, the heap's by-name record, and the namespace it was linked in (`LinkTable.namespace`, §8). A table's entries are dereferenced only by the code of a unit something marks: a frame, a closure, the running code, or a member's constants |
| `pending_escape` | **yes** | Pinned. Value parked while crossing a Rust re-entry boundary; multiple values otherwise travel in ordinary registers as heap values |
| `scratch_args` | yes | Pinned. Empty at every safe point: `mem::take`n while a primitive call holds it, and emptied when the call is done (since #639: the last call's arguments had stayed in it, and a dead key passed to `make-ephemeron` survived a `(gc)`). Rooting it is free and future-proof |
| `prompt_stack`, `dynamic_winds`, `handlers` | **yes** | Pinned, derived. The first two are live stacks, Rust `Vec`s, and stay so in 4e (D5 on #782): `tag`/`handler`/`before`/`after` values, and each prompt's and wind record's `handlers`, what was in effect where it was made, which nothing else may hold once the machine has moved on. The exception handlers are a `HandlerChain` (`patina_core::handler_chain`, #922): one word, the newest link of a chain of vectors that nothing writes after they are made, or `()`. Until #922 they were a live stack too, each record's a heap vector of that stack's words (`Extent<ExceptionHandler>`, 4e.4, #944), which the stack kept until a handler was pushed or popped |
| `code_slots`, `code_units` | no (#942, #943) | The loaded code by code id: each slot's descriptor, weakly, the body its entry in the heap's code store owns, and the unit it belongs to; and the units, each with its members, how many are loaded still, and its escaped bit. Since #942 a body's constants are its descriptor's, traced when the descriptor is marked, and the store traces nothing. Until #942 the store traced every loaded unit's constants, which kept a unit's constants rooted until the collection after its last closure died (#866), and, where a constant is a procedure of a library whose namespace holds a closure of the same unit, the unit and that namespace for good (R-D, #838's audit, §8). The store never traces a unit's link table, which would keep every record a live unit links, and through a procedure's own record the unit itself, for good (4b's start decision 3's gate, `finished_forms_release_code.rs`' `a_redefined_library_s_recursive_procedures_let_their_units_go`). A unit lives while any of its descriptors is marked, and a finished form's unit that never escaped is released with no collection (#338, #943; "Code liveness" below). `(gc-stats)`'s `code-units` counts the units loaded (§6, #836) |
| the stubs' descriptors | **yes** (#942) | Slots: the descriptor of each of the runtime's sixteen stubs, the nine named ones (`wind_jump_code` … `force_code`) and one resume stub per variant (`resume_codes`, the load stub among them since 4e.7, #947), built on first use and kept for the machine's life; a stub's link table is empty and never linked |
| `globals` | **yes** | `env`: the program's environment, during a library's load as after it (#823). `saved_globals`, which held the environments a load's swap set aside so that a library body under it could collect (#677), went with the swap |
| captured continuations | no (#945) | Heap objects since 4e.5, in the collector's blocks or, over 8 KiB, the large-object space since 5d.6 (#1056; `heap/block_continuations.rs`), which nothing on `VmState` holds: a register, a stub frame's window, a closure, a vector or another continuation does, and the marker traces the object's words from there (§4.3's table), its copy of the register stack's frames with their closures and code words (#942, #943) and its extents, each a heap vector of its records' words (#944) or `()`. The object is charged its bytes, a header and its words to a granule, as heap bytes at its allocation, and counted in L with it (D6 on #782). A capture makes the extents' vectors and then the object within one `AssertNoGc` window that ends where the object is stored or handed on (§7); a reader holds the object's head, a `Copy` value, only within an instruction, and reads its words again through the handle where a later step needs them. Until 4e.5 they were `continuation_store` / `delimited_continuation_store`, **weak** side tables (#19) of `Rc<VmContinuation>` snapshots behind opaque `VmContinuationRef { id, bytes }` handles: only this impl reached a payload, and only for ids whose handle was marked (`trace_weak_ids` fixpoint), and entries whose handle died were pruned (`sweep_weak`); tracing them strongly had made every capture immortal (§9.5) |
| `tracer` | yes | Pinned: `StepTracer.pre_regs`/`pre_all_regs`, copies of registers for display (`crates/patina-vm/src/tracer.rs`) |
| `library_registry` | yes | §5.3 |
| `primitive_registry`, `shadowed_primitives`, `replaced_primitives`, `fs` | no | No TaggedValues. `trace_epoch`, which counted the collections the state was lent to for the tables traced by code id, went at 4e.3 (#943) |

**Code descriptors (#942; in the blocks since 5c.3, #1055).** A compiled
procedure is a heap object, its descriptor: a `T_CODE` object in the
non-moving space (`heap/block_code.rs`, core's layout kind `Code`), named
by its address with the tag `1111` (§3.2). Its words are a header, whose length is the
constants it holds inline; the body's address; its unit's link table's;
its first constant's; the fixnum of its constants' number; `unit`, the
VM's id of the code, which step 8 reports once it finds the descriptor
dead; and a host word naming the entry it owns in the heap's code store
(`heap/code_store.rs`, behind `HeapTable`, on the handle table). Then come
its constants, nested descriptors among them (a `MakeClosure` names its
lambda's descriptor by an index into the maker's constants, so `load_unit`
makes each descriptor after the ones it holds). The kind is
`never_barrier`: every word is written as the object is made, and only a
release and step 8 write one again, none of them a value. The entry holds
what the object cannot: the body, a `Box<dyn Any>` the VM made and the entry
owns alone, the instructions and maps, which core cannot name; the unit's
link table, an `Rc` every member's entry shares (O3 (a) on #1055: no raw
pointer on the body, no `Rc` in the object); and, for a descriptor too
large for the space's 8 KiB (about 1,015 constants; 5 of Larceny's 28,825
descriptors), its constants. The
marker scans a descriptor's constants as its kind's tail and traces its
entry through the host field (`CorePayloads::trace`): the link table once a
major however many of the unit's descriptors are marked, and any
out-of-line constants. The body is a `CodeBody` (4e.6, #946): a
`CodeObject`, what the compiler hands the VM, is split at the load into it,
which goes into the store, and its constants and link table. It holds no
heap value and no link table, its name and its unit's register maps are
`Arc`s and its unit's escaped bit an `Arc<AtomicBool>`, so it is
`Send + Sync`, asserted where it is defined (C11, §9.8). The entry keeps the
box as the pointer `Box::into_raw` made of it, and the descriptor's
address, written as a pointer so that it keeps that provenance, the VM's
slot's and its caches' all derive from that pointer, so that no move of a
`Box`, which Stacked Borrows treats as unique, invalidates the addresses
the dispatch loop reads through; the box is rebuilt only where the body
leaves the entry. The dispatch loop holds the running descriptor and its
body in a local variable (`Running`, `docs/VM_RUNTIME.md` §3.3; #1422), reads
constants and globals through the descriptor, and takes up another where a
call, a tail call or a return changes the code.

The reads of a code word, a frame's (`CodeRef::of_word`: the loop's where it
starts and where a return changes the code, a capture's walk of its copy and
the collection's walk of the frames) and a closure's (`Running::callee`,
`CodeRef::of_closure`), are unchecked in a plain build (`Heap::vm_code_parts_unchecked`): each word
is a live descriptor its frame or closure roots, and the checked read
validates it as the marker does, which cost the capture probes up to 4.7%
of their instructions (5c.3). A check build checks each.

The loop's safety argument: it reads the running code through raw pointers
that hold while the running descriptor names its entry. The top frame's code
word roots the descriptor, and nothing collects while the loop holds the
machine, so step 8 never takes its entry; its unit is in use while a frame
runs it, so the VM never releases it; and the non-moving space never moves it,
so its inline constants stay where they are. Where the loop gives the machine
back for an instruction to go on outside, `running`, a traced root, holds the
descriptor until the instruction is done, whatever becomes of its frame. A
return compares words, and a descriptor's word is its address, so a freed and
reused descriptor's granules could match only a word that outlived its object,
which the frames and `running` never hold.

**What keeps a stale word from reading as a new descriptor** (O4 on
#1055, PRD §19). Until 5c.3 a descriptor's object slot came from a free
list of the descriptors' own, so that no other object's slot became a
descriptor's and a value a host held past its collection did not read as
the next form's code. The non-moving space keeps that property by its
blocks: the descriptors have a class of their own in it (`space_id::CODE`,
`Spaces::alloc_code`; 5c.6, #1055), with its own buffer, lane and
recyclable list, so that no other kind's object leaves a hole a descriptor
is allocated in. Only a block with nothing live left passes from another
kind to the descriptors, over the one free list. A stale word of a pair
(`0100`) or of a VM closure (`0101`) is of another tag than a descriptor's. A stale word of
a dead descriptor reads as no live descriptor: step 8 writes `DEAD_STORE`
into its host word in every build (`Heap::forget_dead_descriptors`), and a
check build's sweep poisons its granules, which the accessors refuse. Its
granules taken by a new descriptor, it reads as that one. `trace_sentinels::a_stale_word_never_reads_as_a_new_descriptor`
holds it in every build, the release build included.
`Heap::vm_code_parts_unchecked` checks nothing in a plain release build,
as before; the safe accessors validate the word as the marker does
(`Regions::object_start`).

**Code liveness follows the marks (#943, `PRD/GC_PRD.md` §9.7).** A unit
lives while any of its descriptors is marked: by a frame's code word, live
or in a captured continuation, by a closure's, by `running`, by a stub's
slot, or by another member's constants. Nothing counts: the `Rc` count of a
body, the count of a code's live closures and the register stack's side
vector of the frames' code, which 4e.2 kept beside the descriptors, went at
4e.3, with the closure's copy of its code id and the retired-closure marker.
A body leaves its entry once, by whichever of two paths comes first:
- **the code-release hook** (decision D10 on #782). A major's step 8, run
  while its marks are complete and before step 9 sweeps, poisons or frees
  any granule, moves each dead descriptor's body and link table to the
  store's pending list with its unit, so that no body or table drops in the
  collection, and leaves the descriptor naming no entry. That is also the
  link table's cycle route (5c.3): a table goes when its last
  descriptor's entry does. The VM drains the list after
  the collection, before the collection's record is finished
  (`VmState::absorb_dead_code`, from `after_collection`): it empties each
  body's slot, lets go of a unit whose last member has gone, and drops the
  bodies and tables with no heap borrow held;
- **the eager release of a finished form's unit that never escaped**
  (#338). Each unit has an escaped bit, which every member shares
  (`CodeBody::escaped`, an `AtomicBool` stored and read relaxed since 4e.6,
  #946: until it is set only the carrier running the form references the
  unit, and the release reads it there after the form, so program order
  suffices while one carrier runs the unit; stage 5 revisits it for
  `threaded`): `MakeClosure` sets it with one store through the
  running code, and a capture's walk of its copy sets it for each copied
  frame's unit (`gc_roots::retire_snapshot`), where it reads the body of
  each run of frames in the same code. The walk writes the hole first and
  sets the bit out of its loop: with the hole written after the walk it
  stayed live across it, and with the store in the loop as well the loop
  spilt it and made its constants again at every frame, about 3.5
  instructions a frame, 1.4 to 2.1 points of the capture targets'
  1,000-frame probes; the store's removal alone won back about 0.4 of them
  (2026-11-30). A `Step::Eval` unit does not
  escape by being run: the stub enters its descriptor with no closure
  (decision D4 on #782). When a form's run ends — `execute`, a library body
  form, `vm_eval_expr`, or the stub's `ResumePrimitive` after an `eval` —
  `release_unit_if_unescaped` takes each member's body and table out of its
  descriptor (`Heap::release_vm_code`), with no collection, unless the unit
  escaped, or the stack stands above where the unit's frame was pushed, as
  an error that left a nested run leaves it, which counts as escaping. The
  released descriptor stays until the non-moving space's sweep frees it,
  poisoned: no entry (`RELEASED_STORE` in its host word), no table,
  `Heap::RELEASED_VM_CODE_UNIT` for its unit, and in a check build a body
  address no allocation has. Nothing may reference it, and a check build's
  marker refuses one it reaches, where the payload table reads its host
  word (`CorePayloads::id_of`, `released_code_reached`), as does the
  reference marker's trace (`Heap::trace_vm_code`), with a positive control
  on each side
  (`trace_sentinels::a_check_build_refuses_a_released_descriptor_marking_reaches`,
  `vm_state::tests::a_check_build_refuses_a_released_unit_a_root_still_names`).

Each release drains the hook's buffer first, so the descriptors it hands the
heap are live; the path that comes second finds the entry free or another's,
and takes nothing. Step 8 takes the entry of every dead descriptor that owns
one, by the code store's own list of owners, so no freed descriptor keeps
an entry.

**What a link table's trace must reach (#836).** A unit's table is traced
from its descriptors, so every unit something can run has its table traced,
by construction: the check build's assertion of that, after each collection,
went at 4e.3 with the code-id round it checked, and its two controls with it
(the `SkipCodeIds` switch). What the trace of a table must reach has a
control still: with `test_support::SkipLinkEntries`, which turns on the
collector's switch (`patina_core::test_switches`), a collection passes over
every unit's table, so `(gc)` drops and frees the placeholder a live
closure's unit links, and the closure's next read through it is refused as
a read of a freed pair
(`a_check_build_refuses_a_placeholder_the_pass_dropped_while_linked`). And
a check build's cold read asserts that a placeholder it reads is still its
namespace's store's entry (`LinkTable::read_cold`), which only a pass that
dropped a placeholder a traced table links would leave
(`link_table::tests::a_check_build_refuses_a_linked_placeholder_out_of_its_store`).

**Register retirement (#423, #1410):** the compiler works out which registers
are live at each pc (`docs/VM_COMPILER.md` §10.4), and keeps the bitsets only at the pcs a
frame can be suspended at, through a dense `pc → u16` index into the unit's
deduplicated bitsets, `0xFFFF` everywhere else (#905, GC_PRD §11.1
invariant 2). An outermost
collection replaces excluded slots with `UNSPECIFIED`; a check build writes `DEAD_SLOT`
instead and panics where one is read (#625, §11 item 6). A push fills the
registers of its window that no argument or operand writes the same way
(#714): the window of a frame the runtime pushes, the registers a reused
window grows by, and a stub's next round. A check build fills the window of a
call and the one a tail call reuses too, past the arguments; a plain release
build does not (the owner's rulings: #714's Q-4d3-1, 2026-11-26, and D5 (c) of
`PRD/JIT_PRD.md`, 2026-12-27). There a register the activation has not written
keeps what the stack held at its place until retirement clears it. That word
was written since the last collection, and so names nothing freed: after each
one the VM clears the stack from its top to the end of the memory granted so
far (`LiveStack::observe`, in `VmState::after_collection`), about 1 µs, and
after a deep recursion 4.5 µs for each MiB that it wrote. Either way a register a map calls
live was written by its activation, on every path to the map's pc, which a
check build checks as it compiles each body and again as each walk reads the
register (§11 item 6). A window has its code's registers and no more since
#1410, a reused one too: a tail call to code of fewer gives the others back.

Retirement is the collection's own trace of the register stack, in one pass
(#906, GC_PRD §11.1 invariant 3; `gc_roots::trace_frames`): the root
provider walks the frames, top first, and for each reports its code (once
for a run of frames that share it, #983) and closure and the slots its map
keeps, a run at a time, and overwrites the rest. The walk reads a frame's pc and window from its header, and the top
frame's pc from the stack's own field (`VM_RUNTIME.md` §2.1, #908). Until #906 a pass of its own
(`retire_registers`) cleared them before each collection, at the three
places the VM collects (`maybe_collect`, `collect_for_loader`,
`collect_at_call`), and the derived trace then reported the whole vector;
now `ExecutionState`'s derived trace skips the register stack for the walk,
and those places only lend the state. Clearing, not skipping: a slot the walk
does not report holds no reference once the walk returns, so a wrong map
retains garbage or panics at a read, and never leaves a pointer to a swept
object for a capture's copy, a tracer's register view or the frame's own
next instruction to find. The walk runs only inside a collection, which
only the driver runs, at depth 0 (§7): a nested loop with no driver clears
nothing, since the frames beneath it are suspended in the middle of an
instruction, which may read its operands again. The one nested loop that
collects, a load stub's lent load (4e.8b, #948), has beneath it the load
stub's frame, suspended in the middle of its `LoadLibraryAtCall` at a pc
whose map keeps every register (every stub's map does, #905), and beneath
that frames at their calls' return pcs, which their maps cover as at any
collection: the walk clears only what no frame reads again. The lend
asserts the first in a check build.

Full and delimited continuation snapshots are cleared by the same walk at
capture, in the copy (`gc_roots::retire_snapshot`, before the continuation's
object is made, 4e.5, #945), and with their hole: the register of the
snapshot's top frame its `deliver_reg` names, which the capturing call never
returns into and an arrival writes before the frame runs, and which the map
names as a call's destination. It gets `UNSPECIFIED`, as every call's
destination does in the live frame once the call has read its operands
(#1410, `docs/VM_RUNTIME.md` §3.4), so that a waiting frame keeps nothing
left over from before the call. A
snapshot's trace still visits its every word, so snapshots and tracer
register views never carry deliberately untraced pointers to swept objects.

**A capture's bytes** (#908). A snapshot is a copy of the register stack:
40 bytes of header and 8 a register for each frame, which is what the
frames and registers took as two vectors, and 16 bytes for each run of
frames that share code (until #943). Its handle was charged all of it
(`payload_bytes`, #606); since 4e.5 the copy is words of the continuation's
own object, charged 8 bytes a word with its eight-word head (#945).

Runtime stubs are no longer conservative by omission: each carries a map
that keeps every register at every pc, so a stub's frame is kept by its map
rather than skipped; only hand-built code has no map. A frame at a pc with
no map is the compiler's miss: a check build panics where the walk meets it,
and a plain release build keeps every register of the frame (§11 item 6). A
local variable is no root after its last use (since #1410; until then it was
one until its procedure returned). `reference-barrier` is a use, and roots its
argument through the call, which a focused test pins.

The pause at depth, where the frames are most of a collection's work
(2026-11-23; release builds, a `(gc)` at the bottom of a non-tail recursion
whose frames have 17 registers each, timed in `collect_at_call` from before
the retirement pass to the collection's return, the two binaries
interleaved, three runs each):

| depth | before #906: retirement pass + collection | of which the pass | after: the collection, the walk in it |
|---|---|---|---|
| 1 M frames, 17 M registers | 28.7–29.5 ms | 10.6–11.2 ms | 16.7–17.4 ms |
| 3 M frames, 51 M registers | 90.6–90.8 ms | 36.7–37.0 ms | 54.7–56.3 ms |

`(gc-stats)`'s `last-pause-us` left the pass out before #906 (18.1–18.3 ms
and 53.5–54.1 ms at those depths) and includes the clearing now (16.7–17.4
and 54.7–56.3 ms). With the recursion returned the same `(gc)` takes 65–77
µs on either.

Rust-stack temporaries (continuation-capture register clones, primitive args
in `VmApplyContext` callbacks): **not rooted — handled by safe-point
placement + deferral (§7).** The environments `with_globals` set aside were
one, until #677 moved them onto the traced `saved_globals`, which went with
the swap itself (#823).

**Implementation note (stage 3):** every nested dispatch loop runs with no
driver, under a `NoGcScope` (§7, #702), so any nested `run_loop_until` —
reached via `execute_nested`, a re-entrant primitive, or `eval` — is
deferred by construction. Since 4e.8b the one exception is the body loops of
a load a load stub's `LoadLibraryAtCall` started (`execute_lent`,
`LoopDriver::Lent`, #948), which run with the driver it lent and may
collect. `with_globals`, which pointed the machine's globals at a library
while its body ran, deferred across each substitution until #677 traced the
environments it set aside; #823 removed it, since a body form
reads and defines through its unit's link table, linked in the library's
environment (#824, #836).

Library loading is the case that needed more. The predicate is **"does this
Rust frame hold heap values that must survive across an evaluation call?"** —
*not* which entry point it uses. `execute` versus `execute_nested` is a red
herring: `vm_evaluate_parsed_library` calls `execute_nested` and still needed
deferral, because a loop then decided by the guards alive whether it was
outermost, so a nested call reached from outside any dispatch loop was
equally "outermost". Since #702 a nested entry never is: it has no driver.

Three code paths evaluate a `ParsedLibrary` (VM backend, VM state,
tree-walker), each a near-copy of the others, and when the guard lived at the
call sites one of them was missed — bootstrap died on the first collection.
The guard therefore lives on **`ParsedLibrary` itself**: it holds unevaluated
`body` forms that no root provider can see, so it carries a `GcDeferGuard` for
as long as it exists. The loaders are lent the heap for the call (#707), but
the guard keeps it: its `NoGcScope` holds a clone of the heap, and of its
carrier, until `hand_to` gives the body to the load's registry entry, or until
the value drops. A fourth
loading path is now safe by construction, and the placement is also correct
for a `ParsedLibrary` held beyond a single loading call, which a call-site
guard would get wrong. See §11 on why the debug build is the lane that
localizes failures like this one.

Since #677 a load is rooted instead, so that it may collect. The backends'
loaders hand the body to the load's registry entry
(`ParsedLibrary::hand_to`), which roots it, with the environment the library
is built in, until the load ends (§5.3), and the guard ends there. A load the
backend runs at its top level then collects inside its body forms, which run
in the outermost loop (point D of `PRD/GC_PRD.md` §11.3), before each form is
taken from the entry (5g.6, #1059; `collect_ahead_of_form` on the VM, which a
lent load has too), since the form's expansion then collects nothing, and
where a library's load ends (point B, `collect_if_pending` on each backend),
which is what lets a run of `define-library` forms collect (#614). Since 4e.8b
(#948) the VM's loader for the loads running code asks for
(`vm_evaluate_parsed_library`) hands the body over too, on every path: the
load a load stub's `LoadLibraryAtCall` starts runs its body forms with the
driver that instruction lends, and collects inside them (`execute_lent`);
every other load it runs, beneath a primitive's context or an expansion's
`NoGcScope::cross`, or from a stub frame beneath a nested loop with no
driver to lend, runs its body forms on nested loops with no driver, and
stays deferred for good by what reaches it, its body rooted all the same.
(Handing over on the lent path only would have kept two loops in the
function; a rooted body is stronger than a deferred one.) A
`ParsedLibrary` that is never handed over keeps its guard until it drops; no
loader leaves one so. The two VM loaders, the
backend's and the machine's, stay near-copies, the machine's taking the
lent driver where the backend's takes the carrier's. A program's bare
`import` is processed by the backend itself, from its top level, outside the
desugarer (`patina_frontend::top_level_import_sets`, #677), so the libraries
it loads collect the same way, which is what brought #658's 25 imports from
one 276 MiB window to windows of at most one form's expansion. An `import`
met inside a form, a `begin`'s or a macro's or one `eval` or `load`
evaluates, still loads during the form's expansion, beneath the context the
expansion runs in (§7; point C of `PRD/GC_PRD.md` §11.3).

### 5.3 Shared (both backends)

| Root | Location | Notes |
|------|----------|-------|
| `LibraryRegistry.libraries[*]` | `crates/patina-runtime/src/library_registry.rs` | Each `Library` has `exports: HashMap<String, BindingCell>` **and** `env: Rc<Environment>` — two root sets per library. **`LibraryRegistry::register_roots`** lives in `patina-runtime`, so both backends share the rule, and each registers the registry it makes with its heap through it (#682), as core's `WeakRoots` over the registry (Q3 (a) on #1053: the runtime forbids unsafe code and holds no provider impl), which holds it weakly, reports its derived trace and is not ready while a load holds it; each `Library`'s derived trace (#686) reports each export's cell, pinned: the cell its binding named when the library was built, resolved one hop to the owning cell, or a free cell for an export with no binding behind it (#834, §4.7) |
| `LibraryRegistry.loading_stack[*]` | `crates/patina-runtime/src/library_registry.rs` | A library being loaded: the environment it is built in and the body forms it has not yet run, handed over by `ParsedLibrary::hand_to` and traced, pinned, by the same registered `WeakRoots` (#677). Each entry names the thread that started the load (#688), so a cycle is found per thread, and another thread's import of the same library will wait for the load once stage 9 has threads |
| `ParsedLibrary.body` | `crates/patina-runtime/src/library_loader.rs` | Unevaluated forms between parsing and the hand-over to the load's entry, or for the whole load where nothing hands them over; covered by deferral |
| `Heap.intern_table` | `heap/symbols.rs` | Not a root since 5c.6: weak, its entries dropped with the symbols a major found dead (§9.2) |
| `Heap.handles` | `heap/handles.rs` | What hosts keep across evaluations, each rooted until its handle is dropped: an `Owned` handle's value (#605) — what the `eval_*` methods and `Interpreter::lookup` answer, and the last value of a program the interpreter is running — and an `OwnedEnvironment`'s namespace (#620) — a host namespace from `Interpreter::new_environment` (#835), or one `Heap::hold_namespace` held — queued by `walks::env` and walked in the drain with everything bound in it. Reported by the heap's own roots (`HeapRoots`, `heap/major.rs`; `trace_heap_roots`), so every collection on either backend traces them; visited, not only marked, since a handle's value can be anything. A handle holds its table weakly and keeps nothing alive |
| `HandleTable.parameterize_each` | `heap/handles.rs` | The procedure `%parameterize-swap!` has the machine call for a `parameterize` whose bindings are not all parameter objects (#817): the loop, `%parameterize-each`, which the swap has the machine evaluate on its first use on the heap (`Step::Eval`) and keeps for the heap's life. A field of `HandleTable` rather than of `Heap`, for `root_set`'s reason, traced by its derive; pinned by the sentinel test `handle_table_fields`. Dropped with the table at teardown |
| `HandleTable.standard_ports` | `heap/handles.rs` | The parameter objects `current-input-port`, `current-output-port` and `current-error-port` are bound to (#608): made once per heap on `(patina internal io)`'s first build (`Heap::standard_port_parameters`), each holding one port object and its converter, and kept for the heap's life, so a second build binds the same three. A field of `HandleTable` rather than of `Heap`, for `root_set`'s reason, so its derived trace reaches it when the heap's own roots report the table; visited, not only marked, since a parameter holds its port and its converter. Pinned by the sentinel test `handle_table_fields`. Dropped with the table at teardown. The port each one holds is also cached, by `Rc`, in the interpreter's `Instance` slots, which the store funnel refreshes at every assignment of one (`write_parameter`) |
| `HandleTable.ports` | `heap/port_table.rs` | Not a root: the heap's `PortTable` (#785), the `Rc<Port>` each port object names by number, which hold Rust state and no value, so the derived trace skips the field. The table also records each entry's owner word, by which the sweep's pass finds a dead entry by its object's mark bit (#818) and which a check build's read compares by its bits; it must stay untraced, or every port object would live for ever. On the `HandleTable`, by its own `Rc`, for `root_set`'s reason and so that exit's registry of tables can hold it weakly (§4.6, #786); the table teardown starts takes it over, so a heap keeps one for its life. The sweep's pass takes a dead plain port's entry out as the sweep starts, and the drain after the collection a file port's (§4.5, §4.6). A read, on every port operation, does not mark the table borrowed (`HeapTable::with_unguarded`, #818): it clones an `Rc` and reaches nothing. An entry need not hold its port's last `Rc`: the `Instance` holds the standard ports and caches the current ones, and a host may keep one |
| `HandleTable.code` | `heap/code_store.rs` | Not a root: the heap's `CodeStore` (#942, §5.2's "Code descriptors"), the bodies of the VM's code descriptors, one entry a descriptor, each holding the body's box, as the pointer `Box::into_raw` made, and its owner's word, by which the sweep's pass finds a dead descriptor's entry by its mark bit, as the `PortTable` does a port's; traced, it would keep every descriptor alive. The pass moves a dead descriptor's body to a pending list, which the VM drains after the collection and `heap::teardown` after its sweep, so that no body drops in the sweep; the VM's release of a unit takes a body out first where its form has finished. On the `HandleTable`, by its own `Rc`, for `root_set`'s reason, and carried across teardown |
| `HandleTable.finals` | `heap/finalize.rs` | Not a root: the heap's `FinalRegistry` (#785, §4.6), whose entries name their objects by word (5a.0.7b, #1053), never traced, so that a collection can find them dead, weak by design, so the derived trace skips the field. On the `HandleTable`, by its own `Rc`, beside the `PortTable` whose entries it names, and carried across teardown with it |
| `HandleTable.payloads` | `heap/host_payloads.rs` | Not a root: the heap's `HostPayloadTable` (#987, §4.6), the tree-walker's captures and closures, environment specifiers' environments and macros' bodies with their relinks (#988, #990, #992, #1026), each entry a payload and its owner's word, never traced: the owner's trace arm reports the payload's id and the marker traces it (`trace_host`), so tracing the table would keep every payload alive. The closure read, on every tree-walker call, and marking's read of any kind (`clone_out`) do not mark the table borrowed (`HeapTable::with_unguarded`, as the port table's read, #818); the capture, specifier and macro reads and every write do. On the `HandleTable`, by its own `Rc`, for `root_set`'s reason, and carried across teardown with the registry, whose queue names its entries |
| `HandleTable.placeholders` | `placeholder_store.rs` | Not a root: the heap's `PlaceholderList` (#836), its namespaces' placeholder stores keyed by `env_id`, which the sweep's pass walks to drop every placeholder and weak read-through record no traced link table marked (§4.5, §4.7). Weak by design, so the derived trace skips the field: traced, it would keep every listed namespace's placeholders. It holds stores, never a namespace, by `Rc` or `Weak`; a namespace's drop takes its store off at once (`PlaceholderHandle`). On the `HandleTable`, by its own `Rc`, for `root_set`'s reason, and carried across teardown, so the teardown sweep's pass empties the store of every namespace that outlives the heap |
| `HandleTable.by_name` | `heap/handles.rs` | The heap's by-name record (#836, `Heap::by_name_record`): the record a VM unit's link table links for a name its namespace reaches by a visible scoped definition, read by name (§4.7; or by a macro-expansion alias, until #837's second PR deleted them; the record outlives that stack for the shape that remains, which on a VM heap only the raw `Environment::define_scoped_definition` makes, and #892 owns it, #837's D5). Made once, the first time a link needs it, and rooted here for the heap's life, so that an entry naming it never names a freed pair whatever the tables traced; `None` on a heap no such link was made on, as on every tree-walker heap. A field of `HandleTable` rather than of `Heap`, for `root_set`'s reason. Uncounted. Pinned by the sentinel test `handle_table_fields`. Dropped with the table at teardown |
| `Heap.core_syntax_table` | `heap/mod.rs` | Syntactic-keyword markers (`begin`, `if`, `else`, …), no root since 5c.10: a marker *is* the identity of a form, which bindings and Rust code compare, so collecting one would let the next intern mint a different object for the same keyword, and each is in the immortal space, which nothing frees. Until then they were arena objects every collection marked first |
| `Heap.default_prompt_tag` | `heap/mod.rs` | The default continuation prompt tag (#957), made on first use: `(default-continuation-prompt-tag)` answers it and a prompt with no tag installs for it, so an abort to it must find the same object after any collection. Visited from `trace_heap_roots`, not only marked, since its name is a symbol no table holds, which only the tag's trace keeps (4g.2). Cleared at teardown |
| A compilation's `LiteralPool` | `crates/patina-core/src/literal_pool.rs` | The heap literals of the form being compiled, from its expansion until the code that holds them is traced in its own right (§9.7, #705, #869): registered with the heap's root set for the pool's life, its entries reported as slots. The VM's `load_unit` takes the pool and drops it once the unit's descriptors hold its constants (#942), before the form runs; the tree-walker's `eval_in_env_with` once the form's run returns; and a `Step::Eval`'s is retired to a slot on the heap's `Instance` (`Evaluator::retire_pool`, at most one), released by the next retirement, the start of the driver's next collection, before it marks, or a run's return (§7). So it never holds more than one form's quoted text |
| Macro literals, relinks and environments | `heap/block_macros.rs`, `heap/host_payloads.rs`, `binding_record.rs`, `compiled_macro.rs` | Reached through the macro object when the macro binding is live: the literals the object holds (§9.6); and through its host payload (`MacroPayload`, #1026) the record of each relinked identifier it carries (`MacroPayload.relinks`, #837, §9.6), with the record's cell and the value the cell holds, and its body's `definition_env` and each `foreign_expansions` environment (§4.3). Pinned by the sentinel test `compiled_macro_fields`, whose carried record is in no slot and reachable only through the object, shown failing with the arm's `relinks` line deleted, when the object held them (#837), and again with `CarriedRelink::link` marked `skip`; `a_macros_relinks_die_with_the_macro` pins that the edge lasts exactly as long as the macro |
| In-flight `ExceptionObject.irritants` | `crates/patina-core/src/error.rs:44` | Lives in a propagating `Err` on the Rust stack; covered by deferral (GC never runs during unwinding — safe points are at loop tops, not in error paths) |

### 5.4 A new field, variant or root provider (#623)

The tables above say what is traced; the trace code is where a new field goes
missing. A field that holds a value but has no trace rule is a premature free
that no dynamic check sees while another path still reaches the value: #38
added `CompiledMacro.definition_env` and `Environment.alias_bindings` without
one, and #47 traced `CpsContinuation.resume` after 1.6 days untraced, hidden
because every construction site also stored the value in the traced
`captured_cont_env`. So every change that adds a heap object type, a field to
a traced struct, or a root provider meets two rules:

1. **A full destructure.** A structure outside the heap derives `Trace`
   (`patina_core::Trace`, #686), which takes it apart by name and traces each
   field through its type's `Trace`: a field whose type has none does not
   compile, and a field is left out only by `#[trace(skip, reason = "…")]`,
   whose reason says what it holds instead of a value. Every structure a
   root provider walks derives it (#686): both backends' wind, prompt and
   handler records, `ContValue`, `CpsContinuation`, `CpsExpr`, `Environment`,
   `Library`, `CompiledMacro`, the handle
   table, the library registry, and the machines' state — `VmState` with its
   execution state, frames, continuations, code objects and step tracer, and
   the tree-walker's `Evaluator`, `StepResult` and `StepRoots`. A trace still
   written by hand takes the struct (or variant)
   apart by name, with no `..` and no catch-all arm (`_` or a lone binding
   before `=>`, guarded or not). A field or positional payload that is
   deliberately not traced is written `field: _` or `Variant(_)` (or bound
   to an unused `_name`) with a comment, on its line or the line above,
   saying what it holds instead of a value or which test pins the decision.
   A new field is then error E0027 until someone decides.
   `scripts/check_gc_trace_names.py` enforces both in CI's Clippy job, over
   the functions it lists: `trace_children`, the host payload edge
   (`trace_host`, every kind by name), `trace_payload` and the heap's own
   roots (`trace_heap_roots`) in `heap/gc.rs`, the first two generic over
   `ObjectEdges`, what the trace reports beside a `SlotVisitor`'s (a value,
   payload bytes, a scope set's and a document entry's ids, a link table, an
   ephemeron); a major's roots and payload trace in `heap/major.rs`; and the
   tests' marker (`heap/reference_marker.rs`) — with the walk of a unit's link
   table (`ObjectEdges::link_table`, #943, the reference marker's, and
   `CorePayloads::trace`, a major's since 5c.3); core's walks of the structures shared
   off the heap in `heap/walks.rs` (`env`, `continuation`, `cont_env`,
   `expr_literals`, `drain`, `visit_env`, `visit_env_chain`; D1 (b) on
   #1053); and a VM continuation's words in
   `trace_children` since 4e.5 (#945), whose weak tables had a
   trace of their own (`trace_weak_ids`) until then; the hand-written trace of the running
   code (`RunningCode`, `execution_state.rs`), a slot since #942, its one
   field by name; the VM's walk of its frames (#906), `trace_frames` with
   the `scan_frames` and `scan_window` a capture shares, which takes each
   frame apart by name; and each root provider's `trace_roots`, a call to its
   derived trace — `VmState`'s, the tree-walker's `Evaluator`'s and
   `StepRoots`', core's adapter `WeakRoots` (`heap/weak_roots.rs`, Q3 (a)
   on #1053), through which the library registry's derived trace is
   registered, and a compilation's literal pool's (`literal_pool.rs`). A
   new trace function joins that list, and an `impl` of `RootProvider`,
   generic or not (`unsafe impl RootProvider<CoreModel> for X`), its header
   on one line or wrapped by rustfmt across several, outside test code in a
   file the list does not name with `trace_roots` fails the script, so a
   new root provider cannot go unread.
2. **A sentinel test whose value is reachable only through the new edge**
   (#164's rule). The test builds the struct by a struct literal, so a new
   field breaks the test as well; puts a fresh value in every field that can
   hold one; roots the struct and nothing else; collects; and asks
   `heap::sentinels::Sentinels` whether each value survived, which names the
   field of one that did not, in any build. Deleting the trace line, or
   marking a derived field `skip`, must fail the test: run that once. The destructure forces a decision but
   cannot judge it (`resume: _ // aliased` compiles); the sentinel is what
   judges it. A walk that recurses gets a sentinel down each of its
   branches, not only one. The tests live beside the code:
   `heap/trace_sentinels.rs` for heap kinds, the macro object with each
   of its literals and, through its host payload, its body's environments
   and a carried relink's record, `CpsContinuation`, `ContValue`
   and each branch of the expression-literal walk, and a code descriptor's
   constants and link table (#943); the
   `gc_edge_tests` modules of `environment.rs` and `library.rs`;
   `link_table.rs`'s `link_table_fields` for a unit's link table (#836);
   `vm_state/trace_sentinel_tests.rs` for the VM's records, on the VM,
   for the walk of the frames under a map, where a kept register's value
   survives and a dead register's is freed while its frame lives, and the
   register cleared, at a collection and in a capture's copy (#906), and
   for each holder that keeps a unit's code and table (a closure, a frame,
   a frame of either continuation kind, the running code), with the code
   store alone keeping none (#836, #943);
   `cps_eval/gc_roots/sentinel_tests.rs` for the tree-walker's, on the
   tree-walker; and `library_registry.rs`'s `gc_root_tests`, which since
   5a.3 lend the registry through core's `WeakRoots`, the provider
   `register_roots` registers, so they pin the production path; the
   adapter's own tests are `heap::weak_roots::tests`, and patina-gc's root
   set has its own in `roots::tests`.

This is detection on today's collector. `PRD/GC_PRD.md` replaces it with
generated tracing: `declare_layouts!` for heap kinds (stage 5a) and a `Trace`
derive for the Rust structures that stay off-heap (§14, stage 2).
`declare_layouts!` exists since 5a.4 (#1053), in `patina-gc`: it makes each
kind's `#[repr(C)]` structure and a layout table checked where it compiles
(a kind's tag, header, words and tail, Invariant W, no `Drop`, `RawBits`
raw words, and since 5a.6 a headerless kind of value and fixnum words only,
which the marker's rescan reads as values, until 5c's dispatch through word
0). It generates no trace, and will not: the model is data, and a
collector reads an object by the table through a span it validated inside
one block, whose words may be any bits (T2-A (d) and Q-N1 (c) on #1053,
the owner's ruling of 2026-12-15), as 5a.6's marker, 5a.9's verifier and
5a.8's reference collector do; 5a.6's PR 4, which would have generated
`size` and `trace`, is dropped. Core declares `CoreModel` (`heap/layouts.rs`)
with every kind of heap object, and with its `walks:` and `heap:` clauses
(5a.3's PR 4b), `TreeWalks` and the `Heap`, which
are read: the marker drains the walk state through `CoreModel::drain_walks`,
and the VM reads its frames' maps through the heap a visitor lends. The
collector's own tests run on `patina-gc`'s `TestModel`, and so does the
mark microbenchmark (`crates/patina-gc/benches/mark.rs`, 5a.11), which
times `MarkRegion`'s major for PRD §9.10's constants a, b and c (#1113).

---

## 6. Trigger Policy

- **Bytes are charged at the refill** (5e.4, #1057; `PRD/GC_PRD.md` §8 step
  5). An allocation bumps a buffer (`Heap::alloc_bytes`) and counts nothing.
  Where the buffer has no room, the collector hands it another hole or block,
  and `Heap::charge_refills` charges that whole, less what was left of the one
  before (`LocalAllocator::refilled`), as it charges a large object's own
  bytes; what an object holds outside the blocks is charged beside it
  (`Heap::charge_beside`). The charge **posts a collection** to the heap's
  carrier, the `Mutator` (below), when the bytes charged reach
  `Heap.gc_threshold`, a `GcThreshold { polls, bytes, descriptors }`. They run
  ahead of the bytes allocated by the room the buffers have left, so a
  collection is posted that much early, never late. A reader sees the bytes
  allocated, exactly: `bytes_since_gc` takes the room off
  (`MarkRegion::room`), and the sweep, before which a major retires the
  buffers, settles the account the same way (`Heap::settle_refills`). An
  allocation is counted only in a check build and the census's, whose nursery
  mode is triggered by the count. The threshold is the
  mode made concrete — `GcController::current_threshold`, the single owner
  of that mapping: never for Off, the collector's adaptive `max(8 MiB, 2·L)`
  bytes for On, `n` polls for Stress, 0 polls for Zeal, and for
  each of the last three descriptor pressure's `min(128, RLIMIT_NOFILE / 4)`
  open file ports (below), compared where a file port opens. The backend
  installs it when heap and controller are paired (a bare heap defaults to
  the inert `GcThreshold::NEVER` — policy stays in the controller, mechanism
  in the heap; its L is without compiled code, #1354, below), and
  `GcController::collect` re-installs it after each
  collection, as `GcController::finish_collection` does once more when the
  backend's work after the collection moved L (§6.2) — the only points the
  adaptive term changes. `request_gc` posts
  one from elsewhere, honored in every mode; sweep takes the post. The
  adaptive term is raised by half while its **boost** is on (`Boost` in
  `heap/gc.rs`; 5e.4, #1057, `PRD/GC_PRD.md` §15): two majors in a row that
  the byte trigger brought and that each freed under 1% of what the heap
  held (L as it stood and the bytes charged since) turn it on, since the
  program is growing and the next major would find as little, and the first
  major that frees over 10% turns it off. It is raised once, whatever
  follows, so the target stays under 3·L, or 12 MiB; a major something else
  brought, a `(gc)` say, neither makes the pair nor breaks it, and the finish
  judges again by the L it settles. The free reserve that §15 names with the
  boost is what a decommit leaves beside the room until the next collection:
  a twentieth of what the heap will hold by then, 8 blocks at least
  (`Heap::empty_bytes_kept`, 5e.5; §4.5). `(gc)`
  does not wait for it: it collects at its call (below, and §7).
- **One collection where a program starts to wait** (5e.6, #1057; SD7 of
  `PRD/GC_PRD.md`, the owner's ruling of 2026-12-25; `heap/idle.rs`). A
  program that drops its data and then waits allocates nothing, so no trigger
  comes to find the drop, and the memory stayed its for as long as it waited
  (#616). So a wait has an **idle collection** first, where the heap's
  footprint, its committed and external bytes, is over 64 MiB:
  - **Three waits.** Where the host says so (`Interpreter::notify_idle`, over
    `Backend::notify_idle`; the owner's Q4 (a) on #1057), as the REPL does
    before it reads a line at its prompt; where the program says so,
    `(patina debug)`'s `(notify-idle)`; and a read of standard input that has
    nothing to read. The last two ask for it and are called again (§7).
    A read has something when bytes were read ahead for the program, when
    Rust's own buffer holds some, or when `poll` says that bytes or the end
    have come (`Port::would_wait`). For `read`, whitespace that was read
    ahead is nothing, or the newline after each datum would hide every wait
    but the first
    (`Port::would_wait_for_datum`). A pipe or a terminal opened by name is no
    wait: the file system answers a reader, and no descriptor to ask.
  - **How often** (`Backoff`). One paced major, one that the program's
    allocation brought, comes between an idle collection and the next. One
    that gives back less than 64 MiB, or than a quarter of the footprint,
    doubles that number: 2, 4, 8 and so on. It is 1 again after one that
    gives back as much, and once a paced major finds half as much again live
    as there was at the last doubling. So a program that waits often over a
    large live heap pays for at most log₂ P + 1 of them in P paced majors.
  - **It is a major** like any other, its reason `idle` in the log, but that
    its sweep ends before the wait (§4.5), and that it neither makes nor ends
    the boost, for which it keeps no blocks.
  - **Where collection is deferred there is none,** nor is one posted for
    later (`GcController::collect_at_call` with `AtCall::Idle`).
  - **By mode.** Off and Null have none. Stress and zeal have one at every
    wait, whatever the footprint, so that their lanes try the point.
  - **`PATINA_DETERMINISTIC=1`** leaves reads without one, since whether a
    pipe has anything yet depends on its writer. The prompt, the host and
    `(notify-idle)` keep theirs, which ask nothing of any input. Unset, empty
    and `0` are the default, and any other value ends the process, as `PATINA_GC`'s do.
- **The carrier, the `Mutator` (#699; `PRD/GC_PRD.md` §12 and §14).** A post
  goes to the heap's `Mutator`: a `#[repr(C)]`, 128-byte-aligned block of
  words, at the offsets a JIT will read. Its offsets, size and alignment
  are asserted at compile time. It moved from core's `heap/mutator.rs` to
  `patina-gc` with the collector's contract at 5a.3 (#1053), and core
  re-exports it, with its `event` bits, at the old paths. Its barrier mode
  (0x44) is a cell since 5a.3's PR 5, so a collector can set it through the
  `&Mutator` the contract's `MutatorSet` yields (D7 (a)); `meta_bias` and
  the heap word are written only before the carrier is shared. The carrier that
  holds it stays in `heap/mutator.rs`, with the balance protocol over its
  three Rust-only words (the open `NoGcScope`s, the driver's word and the
  live `Cx`s): `patina-gc` stores the words behind one hidden `unsafe`
  accessor, and only the carrier's `pub(crate)` methods write them, so no
  crate above core can unbalance them (D8 (b)). A `compile_fail` doctest
  on `Carrier` pins that.
  - **Owner posts.** The owner sets its event's bit in `pending` (`GC_MAJOR`,
    the one today's collector uses) and zeroes `reg_limit`, the poll word.
  - **Remote posts.** A post from elsewhere (a signal handler, from #701) sets
    its bit in the atomic `event`, and zeroes `reg_limit` too.
  - **Polling.** A safe point's fast path is one load of `reg_limit`. Sweep
    takes the GC bits and restores the word through `set_limit`, whose fence
    and re-read make a Dekker pair with a remote post (OCaml's protocol), so
    no post is lost.
  - **The poll word is the stack's limit too** (#907, §12). While nothing
    is posted it holds the VM's stack limit, so a frame entry makes one
    compare for both: the address of the stack's top against the word,
    which holds the limit as the address the top has there (#908's 7c; a
    count of bytes before the stack was a reservation). The limit is
    the soft limit, 1 MiB under the cap; the cap while a handler for
    `&stack-exhausted` has that MiB; and the largest value where a machine
    has no cap, as the tree-walker has none. The `Mutator`'s words are all
    spoken for, so the limit to put back after a post is serviced is kept
    beside them on the `Carrier` (`Carrier::set_stack_limit`), which also
    holds the cap for `(gc-stats)`'s `stack-limit`. `docs/VM_RUNTIME.md`
    §3.2 has the machine's side. Compiled code (#1441) asks no more than this
    word before it pushes a frame, so the word is never above the end of what
    the stack was granted either, which the stack's buffer reports
    (`Carrier::set_stack_granted`): it holds the byte past that end, which no
    top that the interpreter polls with reaches. The helpers that compiled
    code calls are of §12's class `Leaf`: they allocate and never collect, so
    a collection that they make due waits for a poll, or for the interpreter's
    next return where it has waited too long (#1205), since then a helper
    does nothing and compiled code leaves (`src/jit/helpers.rs`). They find
    the machine at 0x48, the word of the running green thread to come. A
    primitive that asks for a collection before it makes something large
    (5e.8) has made no use of its one: the helper gives the call up
    (`Heap::call_given_up`), and the interpreter's call of it asks again.
  - **Shared by a pinned `Rc`.** The heap, its byte account, the drivers and
    `NoGcScope`s, both machines and the VM's register stack share the heap's
    `Carrier` (`Heap::mutator`), which derefs to its `Mutator`, as they
    shared the `Rc<Cell<bool>>` flag it replaced. In `Heap` it holds that
    flag's place, one pointer, so the allocator's hot fields keep theirs.
    The `Rc` is pinned (`Pin<Rc<Carrier>>`, made by `Carrier::new`) and the
    carrier is `!Unpin`, because the interrupt cell below records its
    address: safe code cannot move it out of its `Rc` (`Rc::try_unwrap`,
    `Rc::into_inner`, or `Rc::get_mut` and a swap), which left a handle
    posting to freed memory until #1096. A holder clones it with
    `Pin::clone` and keeps the pinned type.
  - **The interrupt handle (#701, `heap/interrupt.rs`).**
    `Heap::interrupt_handle` answers an `InterruptHandle`: an `Arc` of the
    carrier's interrupt cell, which holds a pointer to the `Mutator` and a
    count of the posts in flight. It is `Send + Sync + Clone`, held to it by
    a compile-time assertion (C11), and its `post` is async-signal-safe: it
    counts itself in, loads the pointer, makes a remote post if the pointer
    is not null, and counts itself out, each step `SeqCst`.
  - **Teardown** is the `Carrier`'s drop, whichever holder drops its last
    `Rc`: it stores null in the cell and waits until no post is in flight,
    and only then is the `Mutator` freed. So a poster is either waited for
    or does nothing, and a handle that outlives its heap posts nothing and
    answers `false`.
  - **Servicing a signal** (#701). Any poll takes a posted `SIGNAL`
    (`Carrier::take_signal`), beneath a `NoGcScope` too, where a collection
    stays posted, and the machine raises a non-continuable `&interrupt` there
    (`docs/VM_RUNTIME.md` §3.2; the tree-walker's `raise_interrupt`). Where
    the outermost loop returns, the machines take one posted during the
    form's last returns, which pass no poll (#700). A remote post of a
    collection joins the owner's posts, and the other events, which no stage
    services yet, are dropped. `InterruptHandle::forward_sigint` makes SIGINT
    post `SIGNAL` through a `sigaction` handler while its guard lives: the
    REPL holds one while an evaluation runs, and a script for its whole run.
    A SIGINT that finds the last one still posted, by a program that reached
    no poll since (blocked in a read, or in a long primitive), ends the
    process by SIGINT's default action, as before forwarding.
  - **Reserved words.** They stay zero until a later stage uses them: the
    barrier (7), the register stack's top
    (reserved past 4d, decision A4 on #782), and the words C1 and C10
    reserve.
  - **`ticks`, stress's countdown** (5e.4, #1057). `PATINA_GC_STRESS=n`
    collects at every `n`th poll: arming the threshold sets the word to `n`,
    each poll takes one from it, and the poll that takes the last posts a
    collection, which its own safe point then runs. Every loop's polls count,
    a nested one's too, and so does the end of a library's load at the top
    level. A check build counts at the poll itself
    (`Carrier::count_poll`), before it reads the poll word, which stays the
    machine's own, so its fast path stays the one production runs. A plain
    build's fast path counts nothing: while the countdown is armed the poll
    word is held at 0, so every poll takes the slow path, which counts
    (`Carrier::count_held_poll`). Compiled code that polls would do as the
    check build does, a decrement at each poll it compiles, or take the held
    word. Both count the same polls, so a program collects at the same places
    in either build.
  - **`GcAttrs::non_moving`** (`patina_gc::attrs` since 5a.3, re-exported by
    core at `heap::attrs`) describes today's collector to a future JIT: no
    barrier, no inline allocation, nothing moves, polls fold into
    `reg_limit`, and its `layout` is the table of core's model (5e.1,
    #1057). `BarrierKind` also has a `Card` arm and a `Call`
    arm, which no heap constructs before stages 7 and 6 fix their
    operands, so that the emitters match every arm from the start.
- **The byte account (#606, `heap/account.rs`; GC_PRD §15).** An object
  costs its size in the blocks plus its *payload*, the memory it owns outright
  outside them, which none has since 5d.6 (#1056). Until then it cost its
  slot in an arena and its payload, such as a VM
  continuation's words — its head and its copy of the register stack, 8
  bytes a word (#945; its extents are heap vectors of their own, #944).
  Until 4e.5 a VM continuation's snapshot lived in a side table and was
  charged to its handle (`VmContinuationRef { id, bytes }`), which lived
  exactly as long as the entry (§9.5). An object of the blocks costs its
  size there and has no payload of its own: a vector is charged §6's
  `8 + 8n` bytes, rounded up to a granule (`vector_bytes`, 5d.2, #1056),
  a string `8 + 4n` and a bytevector `8 + n` (`string_bytes`,
  `bytevector_bytes`, 5d.3), where the arenas charged a 24 B slot, or a
  64 B one for a bytevector, and the elements beside it. One function measures a
  payload, and allocation, marking and sweep all call it: marking adds the
  bytes of each object it reaches, sweep credits what died, and L, the
  **live bytes** after a collection, is the marked objects' bytes and
  the external bytes held when the collection was finished, or when it
  swept if no backend finished it (§6.2). Payloads cannot grow after
  allocation, nor can a vector, a string or a bytevector, whose length is in
  a header nothing writes again.
  **The frames a tree-walker payload or a macro captured (#991, ruling 6
  on #782)** are the **frame account**'s. A closure's object is charged its
  16 bytes alone (`HANDLE_BYTES`; its parameters,
  body and scopes are its lambda's shape, shared since 4f.4, #989), and a
  capture its 16, its `Rc<CpsContinuation>` and the
  three stacks it copies (`account::cps_continuation_payload`); both slab entries are the host payload table's capacity
  (§4.6). A frame is charged once, at its first capture in an **epoch**, at
  what it holds (`Environment::frame_bytes`, which names every field: the
  frame in its `Rc`, its spilled slots, index, scoped table with each
  list and spilled scope set, and rare tables; not its names, which are the
  code's), parent-first with every ancestor not charged in the epoch
  (`Environment::charge_captured`, a loop), counted toward
  `bytes-allocated` and the trigger (`Heap::note_frames`). A capture also
  charges each continuation level it is the first in the epoch to take, at
  the level's two continuation entries, `LEVEL_LINK_BYTES` (208 B), by a
  walk from the capture down its chain (`CpsContinuation::charge_levels`, a
  loop over a stack of its own) that stops at the first level frame flagged
  a level in the epoch: a frame belongs to one call and a call returns into
  one continuation, so what lies below was charged with it. A frame that
  more than one evaluation runs in, as a raw frame a host hands to `eval`
  through a specifier of its own is (#831), ends the walk once flagged,
  though each evaluation returns somewhere else (a known undercount). An environment
  specifier (4f.7, #992) charges its frame the same way: a specifier a host
  builds over a raw frame (`Cx::alloc_environment_specifier`, #835) calls
  `charge_captured` at its maker, as `alloc_closure` does, so the frame is
  charged once in the epoch however many closures and specifiers hold it,
  and marking counts it through the specifier's entry (#1003, fixed by its
  own PR after 4f.8). A macro charges its frames the same way, on either
  backend: `alloc_macro_with_relinks` calls `charge_captured` for its
  definition frame and each foreign expansion's frame, so marking counts
  them through the macro's entry while it lives and the settlement
  reclaims them once it dies; the definition frame of every top-level and
  library macro is a namespace, which charges none (#1026). A raw frame's
  cached mutable specifier
  (`Environment::mutable_specifier`) is forgotten at the classification
  that finds it dead (`Environment::forget_specifier`), since a frame a host
  holds only by its `Rc` outlives it; a specifier over a namespace charges none, a
  namespace's own tables being its `NamespaceCharge`'s (§4.6). A frame's
  **stamp** (`u32`: the epoch, a charged flag, a level flag and the flag
  marking holds a level's back under, below) records
  this. The epoch advances at every sweep; each collection's marking, at a
  frame's first visit (the walk state's `seen_envs`, `walks::visit_env_chain`), counts a frame
  charged in the collection's epoch into L at `frame_bytes`, and re-stamps
  it for the next epoch, so a capture after the collection does not charge
  it again, and clears a stale stamp, so the wrap after 2²⁹ − 1 epochs
  leaves no reachable stamp to alias. A level's links are counted, and its
  level flag kept, only where marking reaches the frame as the level of a
  continuation it found live — a capture's own frame and its resume's and
  prompts' levels (`CpsContinuation::for_each_level`), or a pending local
  continuation's in a continuation environment it walks
  (`Environment::count_level_at_mark`): a frame can outlive the capture
  whose links it headed, through a closure, and those links are dead. The
  drain walks the frames a continuation's or an entry's trace queued before
  it counts the level's links (`walks::drain`'s inner `visit_env`), since
  the count reads the stamp the frame's visit wrote. A
  marking and its sweep are a pair: both are
  crate-private, and a check build refuses a sweep of mark bits another
  marking began after. A frame only
  dead payloads reached is not traced, so not counted (ruling 6 (iv)). The
  collection's driver settles the account once the sweep is done
  (`Heap::settle_frames`, called by `drive_collection` before it drops its
  copy of the registered providers; the sweep's until 5a.3's PR 5, Q1 (A)
  on #1053, since the sweep becomes the contract's collector's step at
  5a.12c): what it held at the last collection and has
  charged since, against what this marking counted; the excess is
  reclaimed: the frames only dead payloads reached, or none. There is no
  shortfall: a define that grows a frame charged this epoch charges the
  growth at once (4f.6b; `Environment::charge_growth`, through the
  namespace's account handle, borrow-free), so the account holds every
  live frame at what it holds. A check build keeps a ledger per frame
  (`FrameLedger`), booked where the environments stamp, take a level or
  grow a frame, and recounts against it: each frame's `frame_bytes` is
  measured again at its charged growth (for a frame whose scoped entries
  have spilled, once what it holds has doubled since it was last
  measured) and at each marking that reaches it, against what the ledger
  holds for it — the independent part — and at each settlement the account
  must be never negative, the account equal to the ledger, and every
  byte marking counted booked frame by frame, which check that every
  charge and count went through the ledger. A heap's teardown marks
  nothing and checks nothing. One exemption: a frame alive and unreached
  for a whole wrap of 2²⁹ − 1 collections keeps a stamp that may alias
  the epoch, so a define into it is charged though the account no longer
  holds it, and a capture of it charges nothing; release books the
  shortfall as allocated and reclaims the surplus, and a check build's
  recount would panic on it, which a test that aliases an epoch
  deliberately must expect. So
  allocated = reclaimed + L + the external bytes given back after every
  collection, and L counts each
  frame once. The frames are reported as `host-frame-bytes`, a component
  of `external-bytes` since 5c.11 (#1055; of `committed-bytes` until then),
  between collections an upper figure; those a settlement lets go are
  external bytes given back, and in no reclaimed total. A chain of wrappers
  with no frame is not charged; a closure over a namespace charges no frame,
  the namespace's tables being external bytes already (below), and its code
  is charged apart from both (**Compiled code**, below).
  *Superseded by #991, kept as history:* a closure was charged
  `CAPTURED_FRAME_BYTES` (#637), an estimate of one frame binding one
  parameter, 572 bytes (612 until #837's second PR), for each closure,
  frame or namespace; charged its slot alone before that, closure-heavy
  programs peaked at 64–126 MB. Until #990 its payload had a path of its
  own through allocation, marking and sweep, whose non-leaf
  `payload_bytes` arm cost +0.16–0.40% VM instructions; a variant of its
  own made the arm a leaf. A capture was charged `CAPTURED_LEVEL_BYTES`
  (#656), an estimate of 980 bytes a level, under a mark on each frame that
  never cleared, so a later capture that held the level after the first
  had died was not charged again (#920). Charged its slot alone, 6,000
  captures at the bottom of a 1,000-deep recursion made no collection and
  peaked at 5.36 GiB of footprint; charged the estimate, they collected 666
  times and peaked at 16.8 MiB (release, macOS arm64, 2026-11-24, `main` at
  8e83f889 against #656's branch). Across eleven shapes of recursion that
  account saw 1.03 to 1.71 times what the footprint grew by (#656's PR has
  the table).

  Other shared `Rc` payloads (libraries, primitives) are not charged; a
  macro's body is charged as external bytes by its host payload (§4.6,
  #1026), and a port has none: its slot
  holds only its `PortTable` entry's number (#785), and an open file port's
  buffer is charged as external bytes (below); GC_PRD §15 charges what they
  hold as **external bytes**, through `Heap::charge_external_bytes`, which
  counts toward the trigger and into L. A holder gives them back through an
  `ExternalBytes` handle (`Heap::external_bytes_handle`), which shares the
  total with the heap and needs no heap borrow: a holder usually dies when
  its last `Rc` drops, or gives its charge up
  at classification, under the same borrow (a namespace only dead host
  payload entries hold, #992), and sweep reads the total at its end, so those bytes are out of the L it sets. A holder
  the backend drops in its own work after the sweep gives back later than
  that, and the collection's finish reads the total again, so those bytes
  are out of L too (§6.2, "The finish settles L"). The
  trigger's count is shared with the handle too, beside the installed byte
  threshold and the carrier, so a holder can also *charge* without the heap
  and post a collection the moment it crosses.

  **Compiled code (#1354).** What code holds in Rust is charged as external
  bytes, reported alone as `(gc-stats)`'s `code-bytes`, by a `CodeCharge`
  that gives it back once, as it drops:
  - on the VM each loaded body, its instructions and source map at capacity,
    held by its entry in the code store, so given back by the release of a
    finished form or at step 8, before the sweep sets L; and what a unit's
    bodies share, its link table and its register maps, held by the link
    table, which goes at code release. Pass 5 trims a lambda's vectors before
    it is loaded: their slack was 30% of what they held after a load of
    25 libraries. In a build with the feature `jit`, each block of machine
    code too (#1441, `jit/code_memory.rs`), 64 KiB as a rule, charged while
    it is mapped: a body's machine code goes where the body does, and the
    block with its last body, but for one that stays for the next. A test
    that holds external or live bytes to a few KB takes the blocks off
    (`BLOCKS` in `patina-tests`' `common`);
  - on the tree-walker each lambda's shape, its nodes and the names the CPS
    transform made for them, charged at the first closure made of it. A
    lambda inside it is charged with it, on its own account, so one whose
    procedure outlives the other's stays charged for itself alone. It is
    given back as the shape's last `Rc` drops, in the drain. A form of which
    no closure is made is gone when it ends, and charges nothing.

  What a source location names, its document and its expansion chain, is
  shared with the syntax tables and other code, and is not counted.

  Code counts toward the trigger and the heap's limit, but the target
  doubles L without it (`MajorGc::target`): a VM body holds no heap value, so
  what a major costs does not follow it. With it in, that load's peak rose
  by a quarter on the VM and by half on the tree-walker. The target is half
  the code at least: a program that keeps what it compiles would otherwise
  have a major for every 8 MiB of it, and the tree-walker's majors walk each
  lambda for its literals.

  **Namespaces were the first holders to charge (#615).** An environment
  of either namespace kind (the kind is set at construction, #830) — one
  made without a parent (`Environment::with_heap`): the global environment,
  a library's, and the ones `environment`, `scheme-report-environment` and
  `null-environment` build; or a host namespace, whose parent is the global
  one (`Heap::new_host_namespace`, #835; the owner's ruling (a) of
  2026-11-07 on its question 2)
  — charges its tables once when it is made and
  again whenever one reallocates, and gives them back in `Drop`
  (`NamespaceCharge` in `environment.rs` says what is counted: the struct,
  each table's buffer at capacity, each slot's name, and since #833 each
  spelling's own buffers, kept as a running sum by their writers — the
  list of a spelling's scoped bindings once spilled out of line and its
  index on the tree-walker, the identities of its introduced globals and
  their index on the VM, beside the renamed globals' records and names —
  which a macro that introduces a definition grows at every expansion, and
  which a collection that drops some cuts back to what is left, given back
  from the charge (`NamespaceCharge::let_go`, 5c.9, #1055; until then they
  only grew, 225 bytes a cycle in `hidden-define` on the VM and 97 on the
  tree-walker)).
  A namespace's placeholder store (#836, §4.7) charges the same account
  apart from `NamespaceCharge`: its allocation, its table's buffer at
  capacity and the names it holds, settled as entries come and go and given
  back when it drops. The sweep's pass cuts a table a burst of names grew to
  twice what is left (5c.6, #1055).
  Binding records and cells (§4.7) are objects of the blocks, in L and
  never in a namespace's charge: since #834 each such expansion adds a
  record and a cell, 32 bytes on both backends while they were pairs and 64
  since 5c.8 (#1055), which die with the definition since 5c.9. An
  `(environment '(scheme base))` is charged about 32 KB since #834 took out
  its import links and owners (about 40 KiB when the loop's figures below
  were measured), so a loop of them collects every 8 MiB of namespaces and
  peaks near 21 MB on either backend at 80,000 or 320,000 calls, where it
  plateaued at 2.9 GB; a program that keeps its namespaces raises L with
  them. Frames (`Environment::child_frame`
  and `for_temporaries`, the tree-walker's per call and per `let`) never
  take a `NamespaceCharge` (a frame a payload captured is the frame
  account's, above), and skip the measuring: a scoped binding, which is how the
  tree-walker binds a call's parameters, checks the environment's kind
  before it reads a table's capacity; a plain binding compares the slot vector's
  length with its capacity (a fresh frame's first, nothing); and a frame
  whose vector spills or whose index grows finds in one load that it has no
  charge.
  Each namespace is charged once however many specifiers name it, given
  back at classification, in the drain or at code release (#992), and
  `interaction-environment` answers one specifier, cached on the
  environment (§3.3), so a loop of it allocates nothing. The charge also
  counts the namespace, its binding records and its own cells, through the
  same borrow-free handle (#834): the `namespaces`, `binding-records` and
  `cells` keys below. The `environment`
  loop's figures measured 2026-10-03, release, macOS arm64.

  **So do the syntax tables (#788, #791).** The scope-set table and the
  document tables, each behind a `HeapTable` (§9.1), charge their buffers at
  capacity through a handle of their own as they grow, and give back as the
  sweep frees their entries, before it reads the total. The document tables
  compact as they sweep, and what they charge after a collection is a
  function of the identifiers that live: their entries, with room for twice
  as many rounded up to a power of two, and at least 64. Before they
  compacted, 17 live entries at ids up to 1,838 held 1,839 entries and up
  to 440 KB. They keep that room rather than cut to fit, since the next
  forms' entries would grow the buffer again after every collection, and
  each growth counts as bytes allocated that no collection reclaims. `(gc-stats)`'s `scope-sets` and `documents` count their sets
  and their documents, and `document-bytes` is the document tables' part of
  `external-bytes`, which a reading that holds the namespaces' charge to
  the byte takes out.

  **Open file ports charge too, and count toward descriptor pressure
  (#607).** A file port's descriptor and buffer were invisible to the
  trigger, so a loop that opened files and dropped the ports ran out of
  descriptors (`EMFILE` at the 1,021st open under `ulimit -n 1024`) long
  before a collection would have closed the dead ones, which the drain after
  it does as it takes their entries out of the heap's `PortTable` and drops
  their `Rc<Port>`s (§4.6, #785). Now `Heap::alloc_port`, which every port reaches
  the program through, charges an open file port `FILE_PORT_BYTES` (8 KiB,
  its buffer's capacity) of external bytes and counts it in descriptor
  pressure: the file ports opened since the last collection and not closed
  since. When that count reaches `GcThreshold::descriptors`,
  `min(128, RLIMIT_NOFILE / 4)` with the soft limit read once per process
  (`descriptor_pressure_threshold`), the heap posts a collection, unless one
  is pending already, and counts it in `(gc-stats)`'s
  `descriptor-collections`; Off never does. The port's `FilePortData` holds
  a `FilePortCharge` beside the file, which gives both back when the file
  closes — at `close-port`, or when the port's last `Rc` drops — or, earlier,
  when a collection finds the port's objects dead and their queued entries
  hold its every `Rc` (classification, §4.6), through the shared counts,
  with no heap borrow. Sweep starts the
  count again at its end, so a port it found live counts toward no
  later collection: the charge records the cycle it was made in, and a
  close takes a port off the count only if it was opened since. A loop that
  closes what it opens never posts one, though its charges still count
  toward the byte trigger like the allocations they stand for: 100,000
  opens and closes collect about every 1,000 opens, 98 times where they
  collected once, for 0.25% more instructions on the VM and 0.66% on the
  tree-walker (medians of five interleaved runs against b2a270d, release,
  macOS arm64, 2026-10-04; four other I/O loops, `call-with-output-file`,
  `with-output-to-file`, `read-line` over 14 MB and a million string ports,
  moved by -0.26% to +0.47%). A loop that drops them collects every
  `min(128, ulimit -n / 4)` opens, and finishes: every 128 at a soft limit
  of 512 or more, which the GC lanes raise a lower one to
  (`docs/TEST_ORGANIZATION.md`, "GC lanes"), and every 64 at the 256 a
  macOS shell starts with.

  An open that runs out of descriptors anyway, because the table holds live
  ports or because collection was deferred, collects at its call: every
  primitive that opens a file — `open-input-file`, `open-output-file`, the
  binary ones, and `(patina internal io)`'s `call-with-input-file` and
  `call-with-output-file`; `(scheme file)`'s `call-with-*-file` and
  `with-*-file` are Scheme over the first two — is resumable, answers
  `Step::Collect` on `EMFILE` or `ENFILE` with the file name as its state,
  and opens once more when resumed (`patina_primitives` `io/file.rs`), as
  chibi does. `load` reads its file the same way, keeping its environment
  beside the name, as chibi's does, whose read is `open-input-file`'s. The
  collection runs in every mode, `PATINA_GC=0` included, but `null`, where
  the second attempt fails as the first did. Where collection
  is deferred (§7) it is posted instead and the second attempt fails as the
  first did: there the first `EMFILE` raises, a documented limit.

  The library loader reads the same way (#783). A read of a library's
  `.sld` file, of an `include` or `include-library-declarations` file, or
  their path resolution, that runs out of descriptors is
  `LibraryError::OutOfDescriptors`. Where the load may collect, as at
  point B, the backend runs one collection and parses the library again
  from its beginning (`patina_runtime::library_loader::parse_again_after_collecting`,
  each backend's `collect_for_loader`). That covers a bare top-level
  `import` and a top-level `define-library`, and the libraries they import
  in turn, whose importers' loading entries root what they hold (#677). An
  inline `define-library`'s datum is rooted across the collection by a
  handle. Where the load cannot collect, it posts the collection and counts
  it, and the first `EMFILE` raises: an `import` met inside a form (point
  C), a load from a nested loop (`eval`, `environment`), or one beneath a
  `GcDeferGuard`. An `include` or `include-ci` form, in a program or in a
  library's body, reads during its expansion, under the expansion's guard,
  and raises too, as does `directory-files`'s read of a directory: chibi's
  `opendir` does not retry either, and its `directory-files` answers `'()`
  where Patina's raises the file error. The loader's retry covers the
  `include` and `include-library-declarations` declarations it reads
  itself, not the forms a body expands.

  A string or bytevector port's buffer, the last of what sits behind those
  `Rc`s, is charged since 5e.7 (#1057): what it has room for, from the
  port's object (`Heap::alloc_port`) until the port closes or dies, with
  each growth as a write makes it. A frame a tree-walker closure or capture,
  a specifier or a macro has captured is the frame account's, charged once an epoch at
  what it holds, with its uncharged ancestors (#991, above); one no payload
  captured charges nothing. The
  8 MiB floor is more slots than the 65,536 objects that bounded it before
  #606 (524,288 pairs, or 116,508 of the 72-byte object slots that
  procedures and ports take), so a program whose memory sits there keeps
  more garbage between collections than it did: on the VM, 1,000,000
  string ports peak at 35 MB against 25 before #635 (release, interleaved
  runs, 2026-10-03). On the tree-walker, where #635 alone left
  closure-heavy programs at 64–126 MB, the closures' charge (#637's
  estimate, which #991 replaced) brought every
  row #637 measured below its number before #635 (release, macOS arm64,
  interleaved runs, 2026-10-03): `scripts/benchmarks.py`'s `deriv`
  workload repeated peaks at 25 MB against 28 (80 under #635), its `nboyer`
  and `sboyer` at 28 MB against 34 and 42, its `call/cc`, `ctak` and
  `dynamic-wind` loops at 22–27 MB against 60–74, 2,000,000 garbage
  closures at 22 MB against 75, and 1,000,000 string ports at 26 MB
  against 44 — collected by the closures each iteration makes, not by
  their buffers. #637 has the table.
  It was an allocation count until #606: a 100,000-element vector cost the
  trigger what a pair costs, so 500 of them peaked at 414 MB with no
  collection, and 20,000 VM captures 1,000 frames deep at 3.2 GB. Both now
  peak near 20 MB. The 8 MiB floor is GC_PRD §15's: a small program's
  garbage is bounded at 8 MiB rather than 65,536 objects, so pair-heavy
  programs peak about 10 MB higher than they did, and small programs that
  used to collect once or twice while loading a library now often never
  collect.
- The *decision* is therefore made at allocation time, but **collection still
  happens only at backend safe points** (§7) — inside `alloc_*` the heap is
  re-entrantly borrowed and mid-operation temporaries would be unrooted. The
  safe point reads the `Mutator`'s poll word (one load, no `RefCell` borrow)
  and collects when a collection is posted. §6.1 has the measurements that
  forced this shape.
- Adaptive collection is **always on** since 2026-08-03 (#11; before it, Off
  was the default while the trigger still had a standing cost — see §6.1 for
  the measurements that justified the flip). The environment variables are
  **testing-lane hooks**, not supported user configuration; the grammar lives
  in `patina-core` (`GcMode::from_env`) because the variables are
  process-global and both backends must agree on them. Zeal wins over stress,
  and stress over `PATINA_GC=0`; a `PATINA_GC` value other than `0`, `null`,
  `1` or the empty string panics in every mode, and so does `null` beside
  zeal or stress (#1053):
  | Mode | Selected by | Behavior |
  |------|-------------|----------|
  | On (default) | — | adaptive threshold above: `max(8 MiB, 2·L)` bytes, ×1.5 while the boost is on |
  | Off | `PATINA_GC=0` *(testing lanes only — the no-collection reference run the differential suite diffs against, §11)* | collect only when `(gc)` has been called, or an open or a library read has run out of descriptors (#607, #783); no descriptor pressure |
  | Null | `PATINA_GC=null` *(measurement only — the GC benchmark set's lower bound, GC_PRD §16; 5a.9)* | never collect: no threshold is armed, `(gc)` and a descriptor retry do nothing, and a collection posted anyway (descriptor pressure, a nested loop's `(gc)`) is dropped at the next safe point. Memory grows without bound |
  | Stress | `PATINA_GC_STRESS[=n]` | collect at every `n`th poll (default 1), **bypassing the adaptive `2·L` floor**. It counted allocations until 5e.4 (#1057), when a refill of the allocation buffer became the only place an allocation could be counted; polls depend on neither the byte account nor what a stretch allocates, so at 1 it collects where zeal does. The tree-walker polls at each step of its trampoline, several to each poll of the VM, so its lanes take a longer interval |
  | Zeal | `PATINA_GC_ZEAL=entry` *(the zeal lane, §11 item 7)* | collect at **every** outermost safe point, allocation or not: the threshold is 0, so the collection that lowers the pending flag re-installs it and raises the flag again. Any other value but `major` panics; `entry` is GC_PRD §14's name, and the PRD's other zeal modes come with the redesign |
  | Zeal-major | `PATINA_GC_ZEAL=major` *(5a.9; a check build's mode)* | zeal's trigger, with the verifier on before and after every collection (§11 item 7; Q-Z1 (b) on #1053): every collection is a major until stage 7's minors, so the name says what is collected, not when. It panics in a build without the stale-reference checks, which its verifier reads |

  The verifier is a switch beside the mode, not a mode: `PATINA_GC_VERIFY=1`
  walks the heap around each collection, and `PATINA_GC_VERIFY_ROOTS=1` the
  roots alone (§11 item 7). Each takes `1`, or `0`, empty or unset; any
  other value panics, and so does either one in a build without the checks.
  A backend reads them whatever mode it was made in, since they change no
  output. `PATINA_GC_GENERATIONAL=1` is a switch of the same kind: it gives the
  VM's heap the write barrier (§4.8), in any build.

  Stress deliberately ignores the adaptive floor: 8 MiB is half a million
  pairs, which is the opposite of what a stress lane wants.

  A backend reads the mode once, when it is made. A test that compares
  collecting with not collecting names its mode instead
  (`VmBackend::with_gc_mode`, `TreeWalker::with_gc_mode` and
  `Evaluator::with_gc_mode`, hidden from the docs; `vm_interpreter_gc_off`
  and `tree_walker_interpreter_gc_off` in `patina-tests`' common module):
  under a stress lane's variable its not-collecting side would collect too,
  and fail without anything being wrong (#626). So does a test that must
  collect at every outermost safe point in every lane (`vm_interpreter_zeal`
  and `tree_walker_interpreter_zeal`, #836), and the stress lanes' record
  counts its collections whatever their variable says.
  `PATINA_GC_COUNT_DIR=<dir>` asks each process for a record of how many
  collections it ran, which the stress lanes read to fail a run that did not
  collect (§11 item 9).
- Manual entry points for testing and users: `(gc)` and `(gc-stats)`
  primitives, honored in **every** mode. `(gc)` collects **at its call**
  (#639): it is a resumable primitive that answers
  `Step::Collect(Major)`, and the machine runs a full collection before the
  caller's next instruction, with the caller suspended at the call's return
  pc (§7, "Collections at a call"). Where collection is deferred — a nested
  loop, a library body loaded under a holder's guard — it posts the
  collection for the next safe point that may collect, as every `(gc)` did
  before #639, and counts it in `(gc-stats)`'s `deferred-collections`. This
  is what makes collection testable without process-global environment
  variables. `(gc-stats)` reports `live-objects`, the objects of every kind
  the last collection found live (the arenas' counts by kind, their
  `free-` twins, `allocs-since-gc`, `allocs-trigger` and `last-swept` went
  at 5e.3, #1057), and seven byte keys: `live-bytes` (L, 0 before the first
  collection, and settled when the collection is finished, §6.2),
  `bytes-allocated` (every byte charged, external bytes
  included), `bytes-reclaimed` (every byte of a dead object a collection
  freed, so it grows only at a collection; external bytes given back when their
  holder drops are not in it, nor the captured frames that leave the frame
  account at a collection, #991, 5c.11, so `bytes-allocated` less `bytes-reclaimed`
  also counts every namespace that has died), `committed-bytes` (the
  collector's committed blocks, 32 KiB each, the large-object space's runs
  among them, live or not; 5e.1, #1057; it falls as empty ones go back to
  the system, which `bytes-decommitted` counts, §4.5),
  `host-frame-bytes` (the part of `external-bytes` that is the
  tree-walker's frames, the frame account above, and on either backend
  the raw frames a host's environment specifiers hold, #1003, and the
  frames macros hold that are not namespaces, #1026; 0 on the VM unless a
  host has built a specifier over a raw frame or a macro is defined over
  one) and
  `external-bytes` (what holders
  outside the blocks have charged and not given back: the live
  namespaces' tables, #615, the open file ports' buffers, #607, and the
  syntax tables', the scope-set table's beyond the empty set, #788, the
  document tables', #791, the host payload table's slab, #990, reported
  as `host-payload-bytes`, the live macros' bodies, #1026, compiled code,
  #1354, reported as `code-bytes`, and the frames of `host-frame-bytes`).
  GC_PRD's footprint is `committed-bytes` plus `external-bytes`.
  `host-frame-bytes`, `host-payload-bytes` and `code-bytes` are parts of the
  second that never overlap. `metadata-bytes`, the seventh, after
  `external-bytes`, is the metadata and block table of the blocks the
  spaces have claimed, 2,064 B a block, or 16 for one whose metadata went
  back with its run's (§6.4; GC_PRD §17.1): outside the
  footprint, and counted against the heap's limit (§6.5). `heap-limit`
  reads that limit and `memory-budget` the memory the process may use, or
  `#f` (5e.7, #1057). The key set is
  diagnostic: a key may be added, renamed or removed between releases
  (owner ruling of 2026-12-03 on #782). Two keys report descriptor
  pressure (#607): `descriptors-since-gc`, the file ports opened since the
  last collection and not closed since, and `descriptor-collections`, the
  collections it has posted. Each limit sits beside its use (#663):
  `bytes-trigger` (max(8 MiB, 2 × L), ×1.5 while the boost is on, less what the large objects made since leave of their last pages,
  and no more than the heap's limit leaves, §6.5)
  after `bytes-since-gc`, `descriptors-trigger` (min(128,
  `RLIMIT_NOFILE` / 4)) after `descriptors-since-gc`, and `descriptor-limit`
  (the soft `RLIMIT_NOFILE`) after `open-file-ports`, the file ports open
  now. `ports`, just before it, counts the heap's port objects' entries in
  its `PortTable` (#785), string ports included, and the standard ports'
  objects while they are reachable: a dead port object keeps its entry until
  the collection that finds it, and a file port's until that collection's
  drain (§4.6), so the count is the live ports' only right after a
  collection. `namespaces`, `binding-records` and `cells` (#834) count what
  the namespaces hold: the live namespaces that charge (the global
  environment, each loaded library's, each live specifier's,
  `%parameterize-swap!`'s compile namespace and each live host namespace,
  #835; a frame is not counted); the binding records they hold, one per
  slot, per scoped entry and per read-through record of
  a host namespace's, and, on the VM, one per placeholder and per weak
  read-through record a unit's link table linked (#836), until the sweep's
  pass drops it or a define or an import adopts it; and the cells of their
  own their records name now, a placeholder's own `UNBOUND` cell among them
  (a weak read-through record's is the host namespace's one `unbound`
  cell, uncounted as before), leaving out a frame's imports, a free cell,
  and a cell only an importer's record or an export keeps. Neither sum
  counts a record or cell that only code or a macro's carried relink keeps
  after its namespace dropped (an early or a relinked link's, #837), nor
  the record a link makes afresh: over a frame's import, or the snapshot of
  a frame's keyword that a relinked identifier links. The heap's
  by-name record is in neither. Each is a running sum, raised as a
  namespace or a store makes one, `cells` lowered as a record is
  re-pointed away from an own cell, both lowered by the pass for what it
  drops, and both given back when a namespace gives its charge up, so they
  are exact once the dead namespaces have given theirs up and the pass has
  run, which a collection's classification does for a specifier's
  namespace nothing else holds, and its drain or code release for the
  rest; a test-only
  `Environment::recount` checks them against the tables. Records and cells
  are block objects, counted with the other objects (`objects`), and with
  the pairs until 5c.8. `code-units` (#836) counts the
  code units the VM has loaded and not released (`VmState::code_units`'
  entries): a unit is what one compilation loaded, a form's top code
  object with the code of the lambdas nested in it, kept and let go whole
  (§5.2's `code_slots`, `code_units` row). The VM writes the count beside the
  namespaces' counts as it loads a unit and as it lets units go: when a
  form returns, and after each collection, which a `(gc)` that collects
  finishes before it returns. Since #942 a unit's constants are its
  descriptors', traced only while a descriptor is reached, so a closure
  that only the constants of a unit the same collection lets go reach
  (code `eval` compiled from a datum holding a procedure) goes with that
  collection, and a procedure whose namespace holds a closure of the unit
  whose constant it is is released with the namespace (R-D, §8). Until
  #942 the store traced every loaded unit's constants, so such a closure
  kept its own unit one collection more, and R-D's cycle closed through
  the roots, kept for good (#866); the steady-state driver still reads the
  count after `(gc) (gc)`. The reading form's own unit is counted.
  The tree-walker loads no code, and reads 0, never `#f`. `scope-sets`
  (#788) counts the sets the heap's scope-set table holds, not counting
  the empty set (§9.9): read after a collection, the sets the marked
  identifiers carry, a live macro's literals among them, and each live
  macro's template scopes' set (#789); between collections, those and the
  ones interned since. The steady-state driver
  reads it after `(gc) (gc)`, last of the per-owner keys. A trigger the GC
  mode does not use reads `#f`.
  `minors` and `majors` count collections by kind: every one is a major
  until a nursery.
  On the tree-walker `live-bytes`, `bytes-allocated` and `external-bytes`
  count the frame account (#991, above):
  each frame a closure or capture captured, once an epoch at what it holds,
  and the links of each continuation level a capture took, rather than as
  part of a payload. A frame several closures share is counted once, and a
  closure over a namespace adds none. `external-bytes` holds the
  frames counted at the last marking and those charged since, an upper
  figure between collections; `host-frame-bytes` reports that figure
  alone. A frame's growth after its capture is charged at the define
  (4f.6b), where 4f.6a booked it at the next sweep. Until #991 they
  counted #637's estimate of one frame per closure and #656's estimate per
  level.

### 6.1 Trigger cost — measured, redesigned (2026-08-03, #8), re-measured

The VM's first safe point (#6) re-derived policy per dispatched instruction.
Measured on the VM (M1 Max, release, interleaved A/B/C against `main`, with a
control binary that deletes *only* the `maybe_collect` call):

| Lane | Cost vs `main` | Where it went |
|------|----------------|---------------|
| GC **off** (default) | **−2.5 to −3.5%** | `mode == Off && !heap.borrow().gc_requested()` per dispatched instruction ≈ 0.24–0.34 ns (~1 cycle) |
| GC **on**, zero collections | **−13.7%** | `should_collect` per instruction: a non-inlined call plus two `RefCell` borrows ≈ 1.75 ns |

The control binary reproduced `main` to within noise on every workload, so the
safe point *was* the whole cost — nothing else in the GC integration is
measurable.

The flaw was architectural, not micro: **the safe point asked a question whose
answer only changes when something allocates.** #8 therefore moved the
decision to where allocation happens — `Heap::note_alloc` raised a pending
flag when its count crossed the mode-derived threshold (§6), and every
mode's safe point collapsed to a single flag test. (Since 5e.4, #1057, the
refill of an allocation buffer raises it, §6.) The flag lives outside the
heap's cell (an `Rc<Cell<bool>>` then, the carrier's poll word since #699;
dispatch loops hoist a handle at entry), so the fast path has no borrow either.

Re-measured after the redesign (same rig and methodology; `fib 33` for
dispatch, a 10M-cons churn for the allocation path; 7 interleaved rounds,
medians, round-to-round spread 1–3%):

| Lane | vs `main` | vs control | Reading |
|------|-----------|------------|---------|
| GC **off**, dispatch | **−0.4%** | +1.4% | parity with `main`; the residual vs control is the bare load-and-branch |
| GC **off**, alloc-heavy | **−1.3%** | +1.1% | `note_alloc`'s compare-and-branch is not measurable over the old bare increment |
| GC **on**, zero collections | **−12.2%** (i.e. the penalty is gone) | +0.8% | on-lane now costs the same as off-lane: on-vs-off is −0.2% on the branch, +13.2% on `main` |

The on/off convergence is the acceptance-relevant result: enabling collection
no longer has a standing per-instruction cost, only the pauses themselves.
The remaining ~1% vs control was the flag load and branch before every
instruction, which #700 removed: the VM polls at frame entries and transfer
returns instead (§7), as `PRD/GC_PRD.md` §12 places them. #700 has the
re-measurement.

---

### 6.2 What each collection records (#648)

Every collection is recorded where it runs, in `GcController::collect`
(`crates/patina-core/src/heap/telemetry.rs`). The drain of its finalizers
adds its time to the record's `after` (§4.6), and the backend finishes the
collection with `GcController::finish_collection` once its own work after
it is done, which adds to `after` too: the VM's code release,
timed; nothing on the tree-walker. A record
holds the **reason** — `bytes` (the trigger), `stress`, `zeal`,
`descriptors`, `limit` (the heap grew near its limit before the trigger,
§6.5), `posted` (a collection asked for where collection was
deferred, run at a later safe point), `call` (`(gc)`, an open or a
library read retried after `EMFILE`, at the call that asked) or `idle` (a
program about to wait, 5e.6) — read from
the counts at the
collection, so the allocation path decides nothing new; the **phase times**
of roots, marking, the weak fixpoint (its code-id rounds too, until #943,
and its continuation-id rounds until 4e.5, when the providers' `sweep_weak`,
a phase of its own, `prune`, went too; #945), the heap's
sweep (what was left of the last major's sweep of the blocks included, §4.5)
and the work after it, the drain's and the
backend's, whose sum is the pause; the bytes
allocated since the last collection, found live, freed and held externally;
objects marked and swept, of every kind; and the **wait** since the collection was
posted, in bytes and time.

**The finish settles L (#836).** A collection is complete only when the
backend's work after it is done, and the account with it. The sweep sets L
from the external bytes held as it ends, and `GcController::collect` arms
the threshold from that L. On the VM a unit's link table holds the namespace
it was linked in (§8), so a namespace whose last holder is a dead unit's
table drops at code release, after the sweep, and the sweep's L counts it
live. That is every namespace `environment` made in which a procedure was
compiled, and a redefined library's. Left there, the threshold followed
them: a loop that made one such namespace a cycle had L at about 0.88 of
what it had allocated since the last collection, so each collection came
about 1.76 times further off than the one before, and the steady-state
lane's `env-lambda` reached 345 MiB resident in 32,000 cycles where it now
holds 21. So `finish_collection` settles the account before it completes
the record (`Heap::settle_live_bytes`): L becomes what marking found live
in the blocks plus the external bytes held now, the collector's L follows,
the threshold is armed again through `GcController::current_threshold`, so
each mode keeps its rule, and the record's `live` and `external` say the
settled figures. The blocks' part is the record's `live` less its
`external`, and both are the sweep's own: the L it set, and the external
bytes it read to set it, which `Heap::sweep` hands up with what it swept
for the record to keep. So nothing is marked or measured again, the heap
gains no field, and the difference is exact whatever gave bytes back
between the sweep's reading and the record: a registered provider whose
token dropped while the collection ran is dropped with the collection's
copy of the list, after the sweep, and a record that read the external
bytes a second time took what was left for the sweep's figure, so the
finish found nothing moved. Where the external bytes are as the sweep read
them, on the tree-walker and at most of the VM's collections, nothing is
written. A lower threshold raises the pending flag if the bytes charged
since the sweep already reach it, as any `set_gc_threshold` does; nothing
lowers the flag.

`Heap`'s own completion of the record is crate-private, so
`finish_collection` is the only way a backend completes one, and none can
without the settle. Every collection either backend runs is finished: on
the VM by `VmState::after_collection`, which `poll_slow`,
`collect_if_pending`, `collect_for_loader` and `collect_at_call` each call
once their collection ran, after the code-release hook
(`absorb_dead_code`, #943) and with no heap
borrow held across either; on the tree-walker by `maybe_collect`,
`collect_if_pending`, `collect_for_loader` and `collect_at_call`. A
collection a backend never finished keeps the sweep's L and threshold
until the next one, whose record closes its own. The settle is for the
last sweep's record alone, which it tells by the record's number, the
count of collections as its sweep ended: a sweep that records nothing sets
L itself, and a finish after it must not take an earlier collection's
marked bytes for its own. There are two, neither a backend's collection:
the raw collector a backend's unit tests drive (`collect_for_tests`), which
counts itself, and a teardown, which leaves the count as it was and closes
an unfinished record before it sweeps.

**What the settle did not reach: a dead unit's constants (until #942).**
The settle corrects the external bytes alone; what marking found live in
the blocks stands. Since #942 a unit's constants are its descriptors',
traced only when a frame, a closure, the running code or a stub's slot
reaches one, so the collection that frees a unit's last closure frees its
constants too: L counts none of a dead unit's, and R-D's cycle (§8)
closes through no root. The steady-state lane's `const-lambda` holds SS2
on the VM, L at 253 KiB as on the tree-walker (measured 2026-11-30), and
`gc_vm.rs`'s `a_library_body_s_code_quoting_its_own_procedure_lets_it_go`
pins R-D's answer, the tree-walker's.

History (#866). Until #942 a loaded unit's constants were roots until the
unit was released (§5.2's `code_slots`, `code_units` row, then its
`code_store` row), after the collection that
freed its last closure, so what only the constants of a unit that
collection let go reached was marked by it, counted in its L and freed by
the next: a datum `eval` compiled into a procedure's code, or a procedure
held as a constant, which kept its own unit and that unit's namespace one
collection more; and where that namespace held a closure of the unit
whose constant it was, the cycle was kept for good (R-D). Where such
constants outweighed the rest of what a cycle allocated, 2·L passed what
was allocated and the threshold followed the garbage: `const-lambda` had
its paced collections 8.0, 15.8 and 30.6 MiB apart on the VM, with L at
7.9, 15.3 and 29.6 MiB, where the tree-walker's came every 8.0 MiB with L
at 0.2 (measured 2026-11-11), and its SS2 was red on the VM. The lag was
older than the linking at load, and not the settle's to end.

A collection is posted through one helper, `SharedCounts::raise_pending`,
which, when none is posted yet, notes the time and the bytes charged: once
per collection cycle, so a post that stands while a deferred region
allocates costs nothing more. A **deferral window** is the extent in which a
`NoGcScope` is open — a nested entry's or a holder's — where nothing may
collect (§7); `NoGcScope::enter` and `GcDeferGuard::holding` take their
caller's location (`#[track_caller]`), and the window keeps the location of
the scope that opened it. From these `(gc-stats)` reports
`last-pause-us`, `pause-max-us`, `pause-total-us` and `mmu-10ms`; K16's two
high-water marks (`PRD/GC_PRD.md` §20): `wait-max-bytes`, the most bytes
allocated between a collection being posted and its start, with
`wait-site`, the first window that held it, and `deferral-max-bytes`, the
most bytes allocated inside one window, with `deferral-site`, its opener;
`wait-max-us`, the time to safepoint (C12); and the process's
`resident-bytes` and `cpu-us`. The MMU is kept for windows of 1–100 ms from
every pause and every slice after one (§4.5), evaluating the windows that end
where one of them ends and those that start where one starts, which between
them hold the worst of each length, over a ring of those a window can still
reach, each with the time of all before it. `PATINA_GC_LOG=<path>`
writes each record as a CSV line (`docs/TEST_ORGANIZATION.md`, "GC lanes").

**What a pause did, in counts** (5e.5, #1057; SS3 of `PRD/GC_PRD.md` §17.1).
Times depend on the machine, so each collection also counts its work
(`patina_gc::PauseWork`, `MarkStats::work`), which the log writes and
`(gc-stats)` gives for the last one:
- `last-pause-marked-bytes`: the bytes of the objects it marked;
- `last-pause-root-words`: the words the root providers reported, whatever
  they held, counted where the marker is shown each. The VM's frames report
  their live registers and closures so, and have no count of their own;
- `last-pause-blocks`: what the slices since the last collection left of its
  sweep (§4.5), a block once for each of the two walks, the blocks rescanned
  because the mark stack was full, and the large objects gone over, live and
  dead.

What core's own tables take in the pause (the namespaces' pass, the drain) is
not among them. `sparse-bytes` is no pause's: the blocks the last collection
found live in less than a quarter, which `(gc-stats)` walks the block table
for.

### 6.3 The memory budget, detected (#907)

`crates/patina-gc/src/budget.rs` reads what the process can find out
about the memory it may use (`MemoryLimits::detect`, `PRD/GC_PRD.md` §17.3),
each reading `None` where there is nothing to read, so that detection never
fails startup:

| reading | from |
|---|---|
| physical memory | `hw.memsize` on macOS; `_SC_PHYS_PAGES` pages of `_SC_PAGESIZE` on Linux |
| the cgroup limit (Linux) | the smallest memory limit on the process's own cgroup or a cgroup above it, up to the hierarchy's mount point: `memory.limit_in_bytes` where a v1 hierarchy has the memory controller, v2's `memory.max` otherwise. The cgroup is the one `/proc/self/cgroup` names, found under the mount `/proc/self/mountinfo` lists, below that mount's root |
| the soft `RLIMIT_AS` | `getrlimit` |

B, the budget the PRD's defaults derive from, is the smaller of the first
two (`MemoryLimits::budget`). `MemoryLimits::default_stack_cap` is the main
stack's default cap from it: min(8 GiB, 25%·B), at most a quarter of
`RLIMIT_AS` where one is set, and never below 2 MiB; with no memory known it
is the 8 GiB.

**What reads it.** The VM's stack cap (`HeapConfig::stack_cap`, #907's
second half, with `&stack-exhausted` and the knobs that override the
default), and the size of each heap's reservation since 5a.2
(`MemoryLimits::heap_reservation_for`, §6.4) and its limit since 5e.7
(§6.5). The fitting logic and the cgroup lookup are unit-tested
on both CI legs, the lookup against a procfs and a hierarchy of the test's
own; on the Linux leg a child process run under `ulimit -v` reads the limit
set (macOS refuses to set `RLIMIT_AS`).

The module moved from core's `heap/budget.rs` to `patina-gc` with
`HeapConfig`, whose `stack_cap` reads it, and `GcStats` (5a.3, #1053). Core
re-exports all three at their old paths (`patina_core::heap::budget`,
`patina_core::HeapConfig`, `patina_core::GcStats`), and keeps the Linux
test, since its child builds a heap. `HeapConfig` gained the collector's
policy, `HeapPolicy { generational: false, evacuation: false }`, hidden, whose
`generational` stage 7a gave a setter (§4.8), and `GcStats` gained
`complete`, which every collection sets.

### 6.4 A reservation of address space (#908)

`crates/patina-gc/src/reservation.rs` reserves a range of address space
that never moves, takes physical pages as they are written and gives them
back a range at a time (`Reservation`; `PRD/GC_PRD.md` §11.1, §17.3 and
K13). The VM's register stack lives in one since #908's 7c, and each heap
holds one since 5a.2 (below). It moved from core's `heap/reservation.rs`, which re-exports it,
at 5a.2 (#1053), and since then makes its calls of the system through a
`VirtualMemory` (`patina-gc`'s `vm.rs`), an unsafe trait whose
implementations promise what a region is: `Mmap`, the first two columns
below, or `VecBacked`, the third, as `default_vm` picks for the build.

| | Linux | macOS, other unix | elsewhere (CI builds none), and Miri |
|---|---|---|---|
| reserving | one `mmap`: private, anonymous, read-write, `MAP_NORESERVE` | the same without the flag | one zeroed allocation |
| a page is the process's | from its first write | from its first write | from the start |
| `decommit` of a range | `madvise(MADV_DONTNEED)`, which splits no mapping | a fresh mapping of the same kind over it, `mmap(MAP_FIXED)` | the pages zeroed, and nothing returned |

- **Sizes.** `Reservation::new(wanted, floor)` rounds up to a page. Where
  the system refuses the size (a soft `RLIMIT_AS`, strict overcommit, an
  address space already full) it tries half, and half again, down to the
  floor, rather than fail, and `size` says what there is. By halves, since
  what a smaller reservation leaves is for the allocations after it. An error is the refusal of the
  floor.
- **Decommit** gives back the whole pages inside a byte range, which read as
  zero when next touched; a page the range covers in part keeps its bytes.
  `Reservation::decommit` takes the reservation exclusively, as the register
  stack does (below); the spaces, which the mutator shares, decommit free
  blocks through the unsafe `decommit_shared` (5e.5, §4.5), where all anyone
  may still hold of a block is a reference to cells, valid for any bits.
- **Why a fresh mapping on macOS.** With 256 MiB written and one call made
  over it (macOS 27.2, 2026-11-24): `MADV_DONTNEED` and `MADV_FREE` left the
  footprint at 257.3 MiB, every page in memory and its bytes as written;
  `MADV_FREE_REUSABLE` took the footprint to 1.3 MiB and left it there after
  the pages were written again, until a `MADV_FREE_REUSE` that every push
  would owe; the fresh mapping took it to 1.1 MiB, the resident size to
  1.7 MiB and the pages to zero, in 1.7 ms. Writing the range again took
  12 ms, 47 µs a MiB. The kernel takes the old mapping out before it puts
  the new one in, so a failure could leave a hole that a later mapping of
  anyone's would fill: nothing is known to make the call fail there, and if
  it does the process aborts, as it does where memory cannot be allocated.
- **No guard page**: whoever writes into a reservation checks its end first.

**Each heap holds one** since 5a.2's third PR (#1053), made with the heap
(`heap::reservation::heap_reservation`) and unmapped at its teardown, the
field last in `Heap`. Every heap object is allocated from it.

- **Size.** `HeapConfig::heap_reservation_in` the machine's limits: for the
  default limit, and any set that it holds, `heap_reservation_bytes`, min(16 GiB, 75%·B) (T2-5), and at most a quarter of a soft `RLIMIT_AS`, as
  the main stack's default is (T2-20, 2026-12-07), rounded down to 2 MiB so
  that the size asked is the size made on any page, never below a floor of
  64 MiB (4 MiB under Miri). A refused size halves to the floor, as above. A
  memory that commits what it reserves, `VecBacked`, is asked for the floor
  alone, so that a Miri run neither zeroes 16 GiB nor reads a budget it
  cannot. It is address space and not the heap's limit, which is §6.5's
  since 5e.7 (#1057): the default is four times that limit on a machine of
  22 GiB or more, so that a large object finds a run of blocks in a heap
  whose free ones are scattered. A limit set above it asks for as many whole
  2 MiB as hold that limit's blocks and what the carve keeps beside them,
  past a quarter of `RLIMIT_AS` too, as for a stack cap that was asked for:
  what the system refuses is halved, and the limit held to what it granted.
- **Where it lies** is the system's choice since 5e.1 (#1057). From 5a.2
  until then a placement rule (DESIGN Appendix E.5) asked for it at hints
  from 2⁴⁰ up and took it between 2³⁶ and 2⁴⁸ alone, so that a block address
  was never below 2³⁶, where an arena's index could be. One bound stays: a
  heap word keeps an address in its low 48 bits, and `Regions::new` refuses a
  reservation that ends past 2⁴⁸, which no system answers unless asked for a
  place there. With and without the hint, `nboyer` and `string-ports` count
  the same instructions, within the spread of single runs, on both backends
  (2026-12-24).
- **Full** (T2-5, 5a.2's fourth PR). Whatever claims room in it checks the
  claim's end first with `Reservation::ensure_within`, which past the end
  writes one line to stderr and aborts the process: an abort, not a panic,
  since a `catch_unwind` above the claim would go on with the claim half
  made. The line's write error is dropped, where `eprintln!` would panic on
  a broken pipe. Like any abort it skips the exit flush of the ports a
  program left open (#786). A heap meets its limit first (§6.5), unless a
  large object finds no run of free blocks in all of the reservation. The
  line gives the bytes needed and reserved; how the size was chosen is the
  "Size" bullet's.
- **The carve** (5a.5, #1053; `patina_gc::space::blocks`). The spaces lay
  a reservation out as metadata at offset 0 (one byte a granule), then the
  16 B block table, then data aligned to 32 KiB by the carve itself, with
  as many blocks as fit; a granule's metadata byte is at
  `meta_bias + (a >> 4)`. A 128-block decommit run (5e) is then whole pages
  of data and of metadata on any page up to 32 KiB, counted from
  `data_base`, with no absolute 4 MiB alignment, which neither memory
  promises. An all-zero entry is a free block, so the table needs no
  initialising pass. The block pool claims blocks past a frontier, each
  claim checked with `ensure_within` as above, and keeps a FIFO free list.
- **The small-object space** (5a.5, #1053; `patina_gc::space::sos`), over
  the heap's reservation since 5b.5 (#1054). A mutator allocates through a `BumpBuffer`, the 16 B
  `ap` and `limit` a `Mutator` embeds at offsets 0 and 8, and a
  `LocalAllocator`, what only Rust reads (decision D2). `alloc_slow` never
  collects. Over 8 KiB it goes to the large-object space (5d.1, below).
  Over 256 B it goes to the overflow allocator, empty blocks only. Otherwise it takes, in order:
  the current block's next hole; a recyclable block; an empty block, its
  metadata cleared; a fresh block; and then it stops the process, which the
  heap's limit (§6.5) comes before. The lazy
  sweep reads only metadata and zeroes every hole it passes, one too small
  for the request too (D7), so a block the lazy sweep took to its end
  holds no stale byte (one the catch-up sweep stamped keeps dead
  objects' bits 3–7 until a lazy sweep zeroes their holes, before
  anything is allocated there).
  Objects that mostly die young have an **apart lane** (5c.4, #1055;
  `Spaces::alloc_apart`), a buffer and a block of their own in the
  `LocalAllocator`, since no compiled code reads it: core's VM closures.
  It takes the current block's next hole, then an empty block, then a
  recyclable one, then a fresh one. Empty blocks come first, the reverse
  of the main lane's order, so that its garbage leaves no holes among the
  objects a program keeps; holes come before a fresh block, so that a
  program whose closures leave a survivor in every block commits no
  memory the main lane would not. Over 256 B it is the main lane's
  overflow allocator. With closures in the main lane, `earley`, which
  keeps 1.3 M pairs alive while it makes closures by the million, took
  23.5 ms to mark them at its peak where the arena build took 6.0, its
  20 MiB of pairs spread over 104 MB of blocks where they had filled 66:
  +7.9% cycles, and −14% with the lane. A stage that allocates closures
  inline (stage 6) needs the buffer where its code can read it.
  Classification has one rule and one cursor (D6), the pool's scan over
  the blocks claimed before the last flip, which step 4 advances lazily
  and the slices after the pause take on (`sweep_slice`; 5e.5). The flip keeps the
  free list, whose blocks belong to no space, and the scan counts each a
  major more empty. A block taken this cycle, which the overflow
  allocator can take off the free list ahead of the scan, carries this
  major in `swept_epoch`, and the scan skips it, so a block in use is
  never classified. Since 5a.6's PR 1, the mark (`mark_span` since Q-B1
  (b) on #1053, `mark_object` before) sets an object's
  `STATE` to the epoch, keeping bits 3–7, sets `END` on its last granule
  and adds its granules to its block's live count, re-stamped where the
  count is an earlier major's, from the start byte and the block its
  validation read, so the two load the byte once; and `Regions::object_at` validates the
  extent a word names before anything is traced (`space::mark`): a
  reference on a tag the table uses, in a block of the small-object space,
  a header the table knows on a headered tag, a size from the kind (a
  tailless kind's header bits are a payload, not a length), 16 more for
  `HASH_MOVED`, and an end inside the block. Validation's range check is
  the one check: the entry, word 0 and the metadata byte it reads after
  it, the bytes `mark_span` writes and the words the scan reads inside the
  extent go through unchecked twins (`entry_of`, `meta_in_data`,
  `slot_in_data`), whose contract is an address validation put in the
  data (5b.5 on #1054: with pairs in the blocks the repeated checks cost
  marking a pair 297 instructions against the arena's 102, and the twins
  with the scan, the mark and the push inlined into the drain bring it to
  122). A word whose tag names a kind of a pair's shape (headerless, 16
  bytes, two values: `LayoutTable::names_pair`)
  takes a path of its own (5b.7, #1054): `Marker::pair_at` checks the
  block and its space and reads the metadata byte, with no dispatch through
  the table, and the scan reads the two words with no walk of the kind's
  roles; a word it does not admit, or a pair whose `HASH_MOVED` gives it a
  second granule, takes the general path. Whether a kind has anything to
  visit is a bit the table makes, not a walk of its fields per object. A
  pair scattered as a hash table's buckets cost 159 instructions to mark
  through `object_at` and 118 so (the arena's 94). A prefetch ring between the stack and the scan, which
  cut a synthetic list's mark time by a third, lengthened `nboyer`'s,
  `queue3`'s and `barrier-queue`'s pauses, and was not kept. Any other
  block word the general path has located and marked in this major is
  kept in a 16-slot cache by the address's granule (`Marker::recent`,
  5c.3, #1055), and a repeat needs no lookup, marking being monotonic, as
  for the walk of frames' repeated root (`last_root`): a retained
  continuation copies a code descriptor's word into every frame, and
  validating each by its header cost `ctakdeep` 10% of its instructions
  where an arena slot's bit test had cost next to nothing; with the cache,
  2.6% (a 64-slot cache measured the same). A word the cache does not
  hold whose start byte already carries this major's epoch names an
  object marked already, and skips the validation too
  (`Marker::met`, 5c.4): the catch-up sweep clears every
  older epoch before the flip, so the epoch is there only where this
  marking put it. A closure is sized by its descriptor, so validating one
  reads the descriptor, and a retained continuation holds a closure's word
  in every frame: without this, `ctakdeep` ran 22.6% more instructions
  than with closures in the arena, and with it 7.6% fewer.
  The same look takes an unmarked object of a **plain** kind, headered, with
  no tail and nothing to visit but values (`LayoutTable::plain`), whose
  granules and value words the table holds as bits, computed when it is
  made: it is validated from the block, the byte and the header just read,
  and scanned by its bits, with no walk of its fields (5c.8, #1055). A
  binding record or a cell, met once a collection and about 1,400 of them in
  a bare heap, cost some 220 more instructions than as a pair through the
  general path, and about 70 more so.
  And it takes a **run**, a header and then values, as many as the header
  counts, which is a vector in the small-object space (5d.2, #1056): its
  granules come from the header just read, and its first 256 values are
  scanned with no walk of the kind. A small vector cost 178 instructions to
  mark in its arena, 385 through the general path, and costs 260 so. A
  tail's fixnum is skipped before any test of what its tag names, so a
  vector of numbers costs less to scan than the arena's did. A large vector
  is located the general way, once.
  So a stale word is never read
  or written outside its block, though one that lands on a granule of a
  block in use may pass (decision 3 of 5a.6's plan on #1053). `begin_major` retires the
  buffers, then finishes what the slices left of the catch-up sweep (5e.5), then flips: the epochs rotate
  through three values, so a start byte a major marked reads live again
  three flips later, and a block no sweep has taken to its end in this
  major or the one before (full, recyclable and never taken, or retired
  partly swept) has its earlier epochs' `STATE`s cleared before the flip
  and is stamped with this major. It clears `STATE` alone, so an object
  allocated since keeps its `HASHED` (#1055). Since 5a.6's PR 2 the
  marker (`space::marker`, an `unsafe impl SlotVisitor`) marks what the
  words it is shown reach, through the layout table: it marks an object
  before it pushes it, continues with the first child a scan marks and
  pushes the rest, so a pair continues with its car and pushes its cdr,
  and takes a tail of values 256 words a pop, its rest one range entry.
  A large object's words go two at a time, both passed over by one test
  where neither has a bit every reference has one of (`scan_run`, 5d.6):
  most of a captured stack is fixnums and registers nothing was written to.
  Its stack is a `Vec` grown on demand to at most `max(1 MiB, committed
  block bytes / 32)`. Vectors are in
  the blocks since 5d.2, a record's fields and a `values` object's values
  since 5d.5, and a continuation's words since 5d.6 (#1056), and pop so. An object that would pass that cap, already marked,
  sets its block's `RESCAN` flag instead, and a block whose flag goes
  from 0 to 1 joins the rescan list. Once the stack is empty the marker
  rescans a flagged block, its flag cleared first, tracing every object of
  it this epoch marked by its start bytes: a known header names its
  kind, whose extent is validated as `object_at` validates one
  (`Regions::span_of`), and any other start is a headerless object, every
  word of it to its `END` a value (the interim rule), but a moved hash's
  granule. A stale word that marked a granule whose word 0 only looks
  like a header, or planted an `END` inside a live object, still makes
  it read nothing outside the block. Then it drains the walk state, until none of the three has
  work. Host ids a trace reports and host fields' words are recorded, an
  id once per marking by a bitset of the table's slots, and step 2
  traces them (5a.7's PR 3, below). Since 5a.7's PR 1 ephemerons are resolved
  by key (§9.5): one met with its key live has its datum traced; one whose
  key is not marked yet is chained through its link word to the key's
  other waiters, a map of the marker's holding the chain's first by the
  key's start, and the key's start byte gets `KEYHINT`. Marking a key with
  the hint, pointer-free or not, clears it and queues the chain, so a key
  is looked up once however many ephemerons wait on it, and a chain of
  ephemerons each keyed on the last one's datum costs linear work in
  either order (16K of them in the tests, against a round-based
  reference's n²/8 visits). Step 2 traces the queued chains' datums until
  none is queued; step 3 writes `BWP` (`0x31`) into what still waits, its
  link back to fixnum 0 and its key's hint cleared. A link holds the next
  ephemeron's 16-aligned address or the end, fixnum 1, so a rescan that
  meets a chained ephemeron leaves it; a key validation refuses is live,
  and a provider's report of an ephemeron is weak only where its address
  validates as one and the slots are its own, any other strong and
  counted. A marker dropped early (a panic) unchains what waits. Since 5a.6's PR 3,
  `MarkRegion<M>` (`patina_gc::mark_region`) holds the spaces and runs a
  major, an inherent method beside the contract until the `Collector`
  impl: it retires the buffers of every carrier of the `MutatorSet` it
  is lent, each bound by `bind_mutator` with its record at word 0x50
  (Q-N2 (b) on #1053; `unbind_mutator` frees it), catches up and
  flips (`begin_major`), traces each provider of the `Roots` view once,
  lent ones first, then runs §9.9's steps in order (`STEPS`, recorded in
  check and test builds): the marker's drain; step 2 the one fixpoint
  of ephemerons and host payloads (5a.7's PRs 1 and 3), which until
  nothing is left resolves a woken chain, has the embedder's payload
  table decode a host field's word, or traces a payload through it,
  draining after each chain and each payload, so that a payload
  reaching a key and a datum naming a payload resolve in either order (§9.5: sequencing the weak
  kinds was #130's use-after-free); step 3 the breaking; step 6 the
  table's prune, which queues each payload whose owner the marking left
  unmarked, once (only an owner reports a payload's id, never another
  payload, which the marker asserts), and they join the registry's queue as
  `FinalKind::HostPayload` in one batch; step 7 the finalization registry's classification
  (`patina_gc::finalize`, 5a.7's PR 2): `WeakRegistry::finals`, a
  `FinalRegistry` of young and old entries, each an object's word with a
  `FinalKind` and an id, queues an entry whose object the marking left
  unmarked and ages a young one it marked, and a word validation refuses
  is kept and counted; the embedder drains the queue in id order after
  the collection, and teardown's `drain_all` queues everything first.
  Liveness is the marks', inside the collection: an object allocated
  since the last major has an unmarked start byte, so the contract's
  `is_live` waits for the `Collector` impl. Step 5 is empty: core's weak
  tables, the intern table among them, are pruned with its own at step 6,
  and step 8 releases dead code (both `CoreSteps`, below); step 9 leaves the blocks'
  classification to the slices after the pause (5e.5, #1057); step 10's `MarkStats`, L
  being the marked bytes. The payload table is the model's
  (`ObjectModel::Hosts`, a `HostTable`, `weak.rs`; Q-W1 (b) on #1053),
  which a major borrows through its `WeakRegistry` (`with_hosts`, or
  `lend_hosts` from a registry the embedder keeps). With none lent, a
  major that meets a payload reports itself incomplete;
  lent one, a major is complete
  where nothing went untraced and validation refused no ephemeron's
  report, key, registered object or payload's owner
  (`MarkStats::is_complete`).
  From 5a.12c's switch until 5e.1 (#1057) a major could be lent a **foreign
  space** beside the blocks, core's arenas: a trait whose objects the marker
  queued and traced through it, with a map of the ephemerons that waited on a
  key there. Both went with the last arena. An ephemeron waits on its key's
  hint in the metadata alone (`KEYHINT`, below).
  A major is lent the embedder's own epilogue steps
  (`EmbedderSteps`, `#[doc(hidden)]`; Q-N3 (ii) on #1053, the
  owner's ruling of 2026-12-15): one trait with a method for each of
  §9.9's steps 5 (weak tables), 6 (the embedder's own prune, after the
  lent payload table's, queueing into the registry) and 8 (code
  release), run in their place in `STEPS` with the final marks, each
  asking a liveness callback that answers live for an immediate and for a
  word validation refuses, which it counts
  (`MarkStats::embedder_refused`) and which makes the marking
  incomplete. `()` lends none. Pinned by
  `the_embedders_steps_run_in_their_place_with_the_final_marks`.
  `run_major` (`heap/major.rs`; 5a.12c's first PR) lends a major core's
  payload table as `CoreModel`'s `HostTable` (`CorePayloads`),
  core's finalization lists (lent out of their table for the pause and
  put back) and core's epilogue steps (`CoreSteps`): at step 6, after the
  table's prune, the dead plain ports and placeholders and the namespace
  charges the queued payloads held; at step 7 the major classifies the
  lists; at step 8 the dead code descriptors' entries leave the code
  store for its pending list. **Step 8** (the owner's ruling of
  2026-12-16 on #1141, answering Q-N3's sub-question): the release is
  decided there, in order, under the collection's borrow, and only the
  bodies' drop waits for the VM's drain after `collect` returns, as the
  finalization drain waits; so the second deviation above narrows to the
  drop. Once the major returns, `run_major` takes the dead
  file ports' charges and
  answers the bits for `Heap::sweep_after_epilogue`, the sweep without
  the passes the epilogue ran. `heap::fixpoint_tests` holds it to
  `mark_by_rounds` (`heap/reference_marker.rs`) followed by core's
  classification and sweep: marks,
  breaks, counts, live bytes, the scope-set and document entries kept,
  and the port table, code store and registry the epilogue leaves, on
  every shape there, link tables, handles, the default prompt tag,
  captured frames, ports, payload owners and code descriptors among them.
  Since the switch (5a.12c) every production collection is such a major:
  the heap holds its `MarkRegion<CoreModel>`, over the heap's reservation,
  and `MajorGc` lends it the heap (`Heap::take_region`), marks
  through `run_major` and sweeps with `sweep_after_epilogue`; the
  collection's phases are the major's, with what `run_major` does
  around it and core's own sweep booked to the sweep, and its `complete` is
  the major's judgment (`MarkStats::is_complete`). `mark_by_rounds` and
  core's classification are the tests' reference only.
- **The non-moving and immortal spaces** (5c.1, #1055; PRD §7), tested first on
  `TestModel`; core's first object there was 5c.3's. Each is a space id of the block table, `space_id::NMS` and
  `space_id::IMMORTAL`. The non-moving space holds what must never move,
  allocated old: a mutator's `LocalAllocator` has a lane for each swept
  space (and since 5c.4 an apart lane in the small-object one, above), its
  block, cursor and overflow buffer, and the old allocator's
  buffer beside the non-moving one's lane (no compiled code reads it, so
  it is not in the `Mutator`). `Spaces::alloc_old` takes the small-object
  space's steps over the non-moving space's own blocks: the next hole,
  then a block off its own recyclable list (the pool keeps one a space),
  then an empty block off the one free list, then a fresh one; over 256 B,
  its own overflow block. A non-moving block is `NMS_ACTIVE` while an
  allocator bumps into it and `RECYCLABLE` or `FULL` after, the entry's
  space telling it from a small-object block. Marking, the catch-up
  sweep, classification, the lazy sweep and a check build's quarantine
  and poisoning treat its blocks as the small-object space's
  (`space_id::is_swept`), and an empty one goes to the free list for
  either space; it is swept at majors only, which until stage 7 is every
  collection, and an object allocated old is no more than an object of
  the space until then. The immortal space is the heap's one append-only
  buffer (`Spaces::alloc_immortal`), never retired: a request that does
  not fit takes an empty block, state `IMMORTAL`, the old block's tail
  unused for good. No major classifies, sweeps, quarantines, poisons or
  frees an immortal block, and none marks or scans an immortal object:
  validation refuses it, saying why (`Regions::locate`'s
  `Refusal::Immortal`, from the block's space that its range check reads
  anyway), so an immortal word is live (`liveness`, `is_marked`, an
  ephemeron's key) and counted in `MarkCounts::immortal_refs`. So nothing
  immortal may hold anything mortal (M1): the verifier walks an immortal object it reaches
  (`Regions::immortal_at`) and reports a reference it, or its payload,
  holds to a small, old or foreign object (`ImmortalToMortal`). Each
  immortal object gets `END` on its last granule and its block's live
  count its granules, which nothing reads yet. The conformance suite runs
  every entry twice on each collector: every object in the small-object
  space, and every other object of each carrier in the non-moving space
  (an ephemeron excepted, which lives only in the small-object space,
  §9.5), with immortal leaves among the random graphs' nodes.
- **The large-object space** (5d.1, #1056; `patina_gc::space::los`), which
  holds core's vectors of more than 1,023 elements since 5d.2, its
  strings of more than 2,046 characters and bytevectors of more than 8,184
  bytes since 5d.3, and the bignums, records, `values` objects and VM
  continuations of more than 8 KiB since 5d.4 to 5d.6. What else would pass
  8 KiB is kept out of the blocks (a
  closure's or a descriptor's tail, a symbol's name, go to a side payload). An object over 8 KiB has a
  run of 16 KiB pages to itself, half a block each, and never moves. The
  space takes whole contiguous blocks from the pool, and keeps account of
  pages within them, so that the half block an odd run leaves holds another.
  - *Where a run starts is in the block table.* A block's state is
    `LOS_HEAD` where a run starts at its first page and `LOS_TAIL` otherwise,
    its flag `LOS_SECOND` says one starts at its second, and the entry's
    `next`, which no list uses meanwhile, holds the length of the one that
    leaves the block. So validation (`Regions::large_at`) admits a word to a
    run's start with one entry read, and refuses a word to any other granule
    of its pages; and it refuses a header whose size is not one those pages
    were taken for, so the scan of what it admits stays inside the run.
  - *Pages come* from the recycle cache, the lowest run of the request's size
    class that fits, or of the next class that has one; then from contiguous
    free blocks of the pool, the lowest; then past the frontier, the free
    blocks just below it included. A block on the free list carries the flag
    `LISTED_FREE`, written under the pool's lock, which that search reads: a
    block another space has taken and not yet stamped is not free. A search
    that failed is not made again for as many blocks until one is freed. A
    request nothing can hold stops the process; the heap's limit, below what
    the reservation holds, comes first (§6.5).
    The run last allocated from stays out of the cache's two orders until
    another is split or one is freed, and a sweep files dead neighbours as
    one run (5d.6): the same pages are picked, and filing them each time cost
    an abort that captures 16 KB 1,200 instructions.
  - *Charge.* An object is charged its own bytes at its allocation, as L
    counts it by its granules at marking, and not its pages'.
    `committed-bytes` and `metadata-bytes` count its blocks. The next
    collection is paced by the pages since 5d.6 (#1056): what the object
    leaves of its last page comes off the installed threshold
    (`Heap::pace_by_pages`), which each collection installs anew. Paced by
    their bytes, captures 1,000 frames deep, of 9.1 pages each, held 10 and
    passed the footprint's bound (SS2 of `cont-churn-1000`, 1.02), and
    objects of a little over 8 KiB would hold twice what they count for.
  - *Marking* leaves the small objects' path as it was: the block's space
    fails that path's test, and validation's cold side answers a span whose
    length is 0, which `Regions::granules_of` reads from the header where it
    is wanted, so a span stays 16 B. An entry the mark stack has no room for
    goes on a list beside the stack with what is left of it, since a rescan
    walks one block and the object has many. A tail is scanned 256 words at a
    time, as any other.
  - *The pause* sweeps the one list of runs, `young`, at step 9
    (`Spaces::sweep_large`): a run whose start byte does not hold the epoch is
    freed, its two metadata bytes cleared, since a start byte left behind
    would read as marked once the epoch came round. The recycle cache keeps
    32 MiB past a major and gives whole blocks from its top back to the pool,
    for either space; the slices after the pause take more of them for the
    decommit (§4.5). It stayed in the pause at 5e.5, since its cost is
    the live and dead runs', not the peak's; stage 7 adds the list `old`.
- **Tests.** The sizes tried, over a fake memory; 65,536 reservations of
  8 GiB made and dropped, which a leak would exhaust;
  `heap_reservation_teardown.rs`, one test in its binary, which makes 64
  interpreters of each backend, drops them and checks with `msync` that
  each range's first and last pages are unmapped, and on Linux
  `/proc/self/maps`; `many_heaps` on both CI legs, which fails on a heap
  short of the budget's size, as one is after a refused size; on the Linux leg a child under `ulimit -v`
  of 4 GiB whose heap gets its quarter whole; and for the abort, the unit
  tests' binary run again as a child that claims a byte past the end of a
  reservation, which ends by `SIGABRT` after the diagnostic, and with
  stderr a pipe that has no reader.

**The VM's register stack is in one** since #908's 7c (`VM_RUNTIME.md`
§2.1): the machine reserves its stack's cap when it is built, every write
that extends the stack is refused at the reservation's end, and the poll
word holds the stack's limit as an address in it. The sizes are unit-tested
under an
injected limit; reserving, writing and decommitting on both CI legs, with
`mincore` reading that the pages have gone, and on the allocated backing
too; on the Linux leg a child process run under `ulimit -v` of 4 GiB asks
for 8 GiB and gets 2 GiB.

**The stack's pages go back after two observations** (#909, GC stage 4d.8;
`PRD/GC_PRD.md` §17.1 and M5). A deep recursion that returned used to leave
its pages with the process for good: 1,304 MiB resident after 10 M frames,
which no deterministic reading saw.

- **What the stack has reached is tracked at no cost to a push.** The
  reservation grants room in steps of 256 KiB (`Reserved::grant`). A push
  compares against the granted end, where it compared against the
  reservation's, and a write past the granted end takes a path out of line
  that grants the next step. So the granted end bounds how deep the stack
  has been since it was last reset. A 10 M-frame recursion takes the path
  out of line some 5,200 times.
- **A collection is an observation** (`VmState::after_collection`, after
  the pause's accounting). The pages above what was granted since the
  observation before go back through `Reservation::decommit`, and the grant
  is reset to the stack's top. The first MiB never goes, so a stack that
  moves within it makes no call to the system at any collection.
- **So a recursion's pages are held through the first collection after it
  returns and go at the second,** as an empty block is decommitted after
  two majors. A program that recurses as deep between every two
  collections keeps its pages, with nothing given back and written again.
  One that goes deep less often than it collects pays for the pages each
  time. Measured 2026-11-25 on the Mac of the reservation's table above,
  on a program that does nothing else: twenty cycles of a 1 M-frame
  recursion and two `(gc)`s took 0.74 s where they took 0.62 s with the
  pages kept (+19%; +21% in cycles and +8% in instructions), which is
  46 µs for each MiB given back and written again. With one `(gc)` a cycle
  the two read the same, and so does a list of 1 M built by recursion
  twenty times over, whose collections come one to a cycle.
- **Giving pages back is outside the pause's record, and not free:** the
  1.3 GiB of a 10 M-frame recursion cost 112 M instructions and about
  10 ms, once. Where `default_vm` picks `VecBacked` (a target other than
  unix, and Miri) the reservation is one allocation, a decommit zeroes it,
  and the key falls though nothing went back.
- **`(gc-stats)`'s `committed-stack-bytes`** is the committed end: what was
  granted and not given back, so within 256 KiB above what was written.
  The buffer publishes it on the heap's carrier where it moves
  (`Carrier::set_stack_committed`), and it is 0 on the tree-walker.
  `committed-bytes` does not count it, and the steady-state clauses, which
  read committed plus external bytes, do not see it: 4d.9's lane reads the
  key (#910).

After 10 M frames and two `(gc)`s the key reads 1,048,576 and the process
holds 8 MiB resident, where a program that never recursed holds 7 MiB.

### 6.5 The heap's limit (5e.7, #1057)

A heap has a limit from its creation (`crates/patina-core/src/heap/limit.rs`):
`HeapConfig::max_heap`, `--heap-max` or `PATINA_HEAP_MAX`, held to B (§6.3)
and never under 16 MiB, and otherwise min(4 GiB, 75%·B) (the owner's rulings
of 2026-12-25 on #1057: Q2 the 4 GiB, Q6 what is counted). It is also held to
what the reservation can hold, which a small `RLIMIT_AS` cuts.

**What it counts:** `committed-bytes`, `metadata-bytes` and `external-bytes`.
Not the VM's register stack, which has a cap of its own, nor the calls the
tree-walker has pending, which nothing counts (ruling 6 on #782).

**How a heap keeps to it.** Allocation goes on between a collection's post
and the safe point that runs it, so a collection is posted a reserve short of
the limit: 64 MiB, or a 16th of a limit under 1 GiB. A primitive's call has no
safe point in it, so what one call allocates in small objects, a
`vector->list`'s pairs, has to fit there too: four million pairs from a limit
of 1 GiB up. Three things post it.

- *The byte trigger*, held after every collection to what the limit leaves
  above L with L's metadata taken off (`Heap::within_limit`). A steady
  program whose 3 × L and metadata fit under the limit is paced as if there
  were none; one with more live is collected more often.
- *A new block.* Objects may be scattered over more blocks than their bytes
  fill, so a refill that finds the pool has committed a block since the last
  one reads what the heap holds, and posts past the reserve
  (`Heap::note_growth`). A refill that took no block compares two words.
- *What is held outside*, external bytes and frames, where it brings the heap
  there while the heap keeps free blocks: each charge is taken off what was
  left beside the blocks (`SharedCounts::take_external_room`), and the
  collection posted gives the free blocks' memory back.

Such a collection's reason in the log is `limit`, unless the byte trigger had
been reached too. A check build keeps what a collection freed out of reuse
for two more, so there the trigger is a third of what the limit leaves.

**Where it cannot, the program is raised `&heap-exhausted` (5e.9, #1057)**,
non-continuably: an error object whose message is "heap exhausted", which
`(patina limits)`'s `heap-exhausted?` recognises, and whose irritants say
what the heap is like (below). Uncaught it is an error like any other, whose text names the two
settings. Two places raise it: a call that asked for more room than there is,
before it has changed anything (below); and the safe point whose collection
found the heap full (`Heap::exhausted`, read by both machines right after the
collection they ran), which abandons what the program was doing there, as an
interrupt does. A collection at a call, `(gc)`'s or a wait's, raises nothing.

**What it says (5g.3, #1059; `Heap::heap_full`)** is the limit, what the heap
holds of it, and what grew most: a name `(gc-stats)` has, or `#f`. The heap
notes what it keeps at each collection that finds less than half of the limit
live, and the condition compares with the last of those. The collection
before would be too near: close to the limit a growing program has one every
few percent, and what grew between two is chance. Growth under a 64th of the
limit is none, and the program asked for too much at once. Otherwise the name
is the first of these that accounts for its part of it:

- `code-bytes` or `document-bytes`, for half of the bytes;
- the count that grew most of `symbols`, `ports`, `binding-records`,
  `namespaces` and `scope-sets`, for one in every 256 bytes: what each counts
  has an owner of its own, so a program can keep too many and not see it;
- `external-bytes`, for half of the bytes, as the text of a port in memory;
- `live-bytes`, the program's own objects.

After a collection the heap gives back the memory of its empty blocks as far
as it is in the reserve, and keeps the rest: a program that lives near its
limit would only take it again. It is full in two cases
(`Heap::check_limit`):

- *What is live leaves less than a 64th of the limit before the reserve.* It
  would otherwise collect again and again for next to nothing.
- *It has less than half of the reserve left, and has taken of it:* a block
  since the last collection, or a block's worth outside them over the least
  held there since that last counted. Less is no sign that it fills up: a
  file it has open, or the code of the form that runs. Much less than the
  limit may be live: an object over 256 B needs an empty block until
  stage 8, so a heap whose every block holds something has no room for one,
  and had a collection for each block it took of the reserve (#1345). What is
  held outside grows with no block taken where a program keeps compiling, and
  brought such a heap to its limit untold (#1354). A check
  build waits for the third collection that finds this, since it holds what
  the last two freed.

**The handler runs in what is left of the reserve**, with everything the
program holds still held: the next collection is posted halfway from what is
held to the limit, and raises another condition if it finds the heap full
still, in the handler's dynamic environment. Each has half the room of the one
before, down to 256 KiB: a refill is charged for the whole block it takes, so
less than a few of them would bring a collection every few hundred bytes. A
program that lets go of what it held carries on. A `guard` whose clauses may
all decline captures a continuation where the condition is raised, as for any
error, so that it can raise the condition again from there. On the VM that
copies the stack, and on the tree-walker it charges the frames: from a
recursion so deep that the limit has no room for them, the capture is refused,
and the `guard` tries its clauses without it (#1346; `docs/VM_RUNTIME.md`).
One whose last clause always takes the condition, and `with-exception-handler`
with an escape made outside, capture nothing at the raise.

**Where the reserve runs out before a safe point can raise, the process
stops**, by an abort after one line on stderr that names the limit and the two
settings, and after what the program wrote to the file ports it has open is
written out, as at an exit: when a refill takes a block and what is held is
past the limit after every free block's memory was given back; and when one
object that no call asked room for is larger than the limit by itself. What
is charged outside the heap with no room asked for, the frames a capture holds
or a host's bytes, may have taken it past its limit by then: the first
collection that finds it so leaves it 256 KiB more for a handler, and the
process stops where a later one finds more than that, unless the heap was
within its limit in between. No object's memory is written before the refill's check, so it takes
none. With no collector (`PATINA_GC=0`, `null`) nothing is posted, the heap
grows to its limit, and only a large request raises.

**A large request has a collection first (5e.8, #1057).** One call may ask
for more than the reserve, while a table the program has just dropped is still
counted. So a call that may make something as large as the program asks, and
that is more than 64 KiB, first asks whether the limit has room for it
(`Heap::room_for`). If it has not, once the free blocks' memory is given
back, the machine collects at the call and makes it again (§7, "Collections
at a call"), once: what fits then goes ahead, and what does not raises
`&heap-exhausted`. A check build has the memory of what a collection freed two
collections later, so there the call is made again up to three times. Nothing
is collected for a request larger than the limit, nor where nothing may
collect at the call, beneath a `NoGcScope` or with no collector: such a call
raises at once. Three kinds of call ask:

- *The primitives that make something of a size they are told or can read*:
  `make-vector`, `make-string`, `make-bytevector` and `make-list`; the
  copies, the appends (but a list's), the conversions among lists, vectors,
  strings and bytevectors, a list counted by its pairs; the case mappings of a
  string; and `get-output-string` and `get-output-bytevector`.
  Each is registered as `PrimitiveFn::sized`.
- *A write to a port in memory and a read of a given length.* A write asks
  for what the port's buffer grows by, which is charged outside the heap, so
  that the buffer never takes the process past the limit. `read-string` and
  `read-bytevector` ask before they take anything from the port. A program
  that reads a whole file asks for far more than there is, so where the count
  may not fit they first look at what is there, no further than the read would
  wait for (`Port::ahead`), and ask for that.
- *The VM's captures*, `call/cc` and `call-with-composable-continuation`,
  which copy the stack. The tree-walker's copy none: what a capture there
  charges is frames that exist already.

What is asked for may take the reserve: the call's return is near a safe
point. What makes many small objects without saying so first, `append` or a
`read` of a long datum, still has only the reserve.

**Before what runs long with nothing collected (5g.6, #1059;
`Heap::make_room_ahead`).** Nothing collects while a form is expanded, nor on
the tree-walker during the whole of a load that a call asks for (§7), and
nothing can be raised from there. Such a stretch may take more than the
reserve: the longest form of a bundled library takes 22 MiB, and
`(patina proof)`'s load on the tree-walker 330. So before each form of a
library's body, and before a load that a call asks for on the tree-walker, a
machine has a collection where the heap leaves less than 32 MiB for a form or
512 for a load, or than a quarter or a half of a limit too small for that,
and a 64th of the limit was allocated since the last one. Of 32 programs that
keep 20% to 60% of a limit of 64 to 256 MiB and load `(srfi 146)`, 11 were
stopped before this and one is since. That one keeps 40% of 64 MiB, where a
form has a quarter of the limit and needs more. A stretch that takes more
than the live data leaves still ends the process. A limit of 1 GiB or more
has a reserve of 64 MiB, so there a form asks for nothing new.

**What was planned and is not there.** A last collection that also drops
caches would find none: an expansion keeps no memo, unreachable code goes at
any collection, and shrinking a port's buffer takes a second one first. A
guard that counts collections which free little is what the first case above
does without a counter: just under it, at 86% of the limit live, a program is
slow and still gets on (the measurement is on #1059). A soft limit, which
would have the heap collect earlier to stay small and never fail a program,
is #1379. One limit for several heaps is #1376, and a host's callback that
raises the limit #1377; `HeapConfig::heap_ceiling`, which would reserve more
than the limit for such a callback, waits for that.

## 7. Safe Points and Re-entrancy

**Invariant: GC runs only when every live value is reachable from a registered
root, and no borrow of the heap's cell is outstanding.**

Both backends stash live values in Rust-stack locals mid-operation (VM
continuation-capture temporaries, `mem::take`n buffers, primitive argument
vectors; tree-walker nested trampolines; the VM's globals-swap windows until
#823 removed the swap). Rather
than shadow-stack rooting every such site (invasive, error-prone), v1 uses
placement + deferral:

1. **Safe points are the poll sites**:
   - VM (#700; `PRD/GC_PRD.md` §12): no longer every instruction. It polls
     at four kinds of site:
     - **A closure's entry.** The call, tail-call and self-tail-call paths, in
       the dispatch loop (`Running::entry_polls`) and outside it
       (`call_closure_resolved`, `tail_call_closure_resolved`,
       `self_tail_call`), poll once the callee's frame is complete. The frame
       is still at its pc 0, whose map lists the arguments. Stub frames,
       and the thunks they run, need no entry poll of their own, since a
       loop's back edge is a call that polls (below).
     - **A generic call's return:** a continuation reinstated, a parameter
       or a control primitive answered, and a shadowed primitive's
       deoptimized call.
     - **A loop's escape landing.**
     - **The driver's entry.** Each loop polls once at its start, so a
       top-level form runs a collection posted before it, however few calls
       the form makes. `PRD/GC_PRD.md` §12's return to the driver is served
       here, so a collection posted in a form's last returns waits through
       the next form's reading and expansion.

     **What a poll costs.** A poll is a load of the `Mutator`'s poll word
     and a compare of the stack's top with it (#907),
     made only at these sites; no other instruction pays for it. Counting
     the top from the two vectors' lengths costs a call about six
     instructions more than the load alone did, 0.5–0.7% on `fib`, `tak`
     and a deep recursion (2026-11-24), until 4d.7 made the top an address
     the frame entry already has. The
     alternative measured worse: testing every dispatched pc for 0 caught
     every frame entry by construction, and saved the instructions but not
     the cycles. A branch taken on almost every instruction cost the
     dispatcher's indirect jump some prediction (#700).

     **Why every loop passes one.** The compiler's jumps only go forward,
     which debug builds assert, so a loop's back edge is a call of a
     procedure, and each such call polls: at a closure callee's entry, or on
     a generic call's return. A primitive that calls a procedure does so
     inside the generic call that dispatched it (a control primitive),
     through a `Call` in a stub's code (a resumable primitive, `force`, the
     raise stub), or on a nested loop, which polls at its start.

     **State at a poll.** All state is in `VmState` fields, capture
     temporaries are dead, and `scratch_args` is restored.
     Retirement reads each frame's map at the pc it resumes from.

     **Returns are not poll sites**, as in Chez, but one runs a collection
     that has waited past a bound (#1205). A collection posted during
     a long run of returns waits for the next poll, or for the bound: a deep
     recursion's ascent, which in `deeprec` and `deep-unwind` conses at every
     level.
     - **The wait.** That is about 15 MiB of allocation at depth 10⁶ (K16's
       first high-water mark, up from almost none), below K16's line, the
       larger of 64 MiB and a quarter of the pacing target. The time to
       safepoint (C12) is the ascent's: 11 ms in `deeprec` and 52 ms in
       `deep-unwind`. Before #700 they were 5.5 and 1.7 ms, the time to
       retire the deep stack's registers, which the clock includes.
     - **The trade.** The collection then runs with the stack shallow, so
       `deeprec`'s largest pause fell from 17.6 to 5.5 ms, and
       `deep-unwind`'s from 13.9 to 7.1 ms, with its peak RSS 329 → 309 MiB
       (#700).
     - **The bound.** The wait grows with depth times the allocation per
       level, so K16 watches it, and without a bound a recursion 300,000
       deep that made a vector of 100 at each return waited 225 MiB. So a
       return reads the poll word, and where something is posted asks
       whether the collection has waited `telemetry::WAIT_BOUND`, 64 MiB of
       allocation since the post (`Heap::collection_overdue`), and if so
       runs it, as a poll would (`collect_if_overdue`, #1205). Its frame is
       then at the pc it resumes from with the result written, as after a
       generic call that answered at once. A heap in the reserve of its
       limit (§6.5) has it collect at once, since the reserve may be less
       than that bound, and there it raises `&heap-exhausted` where a poll
       would (5e.9, #1057). It services nothing else: an interrupt waits for
       a poll. A return that polled outright would
       trace the deep stack at every threshold, which is what #700 took
       away. `test_support::CollectAtReturns` collects at every return, for
       the detector in `gc_vm.rs`. The tree-walker's trampoline polls at
       each step, returns included.
   - Tree-walker (#5): top of the trampoline loop in `run_trampoline`
     (`cps_eval/mod.rs`, the one loop every run shares since 2026-09-10). The
     entire machine state is `current_step`, which the safe point passes as a
     transient root along with the `expr` the trampoline was entered with (its
     literals stay live for the call).
2. **Who may collect** (#702, `PRD/GC_PRD.md` §11.3): the holder of the
   carrier's `GcDriver`, and only at depth 0, with no `NoGcScope` open.
   - **The driver.** `GcController::safe_point` and `collect_at_call` take a
     `GcDriver`, so a loop without one cannot reach a collection. There is
     one per carrier (C2): the `Mutator` marks it held, and
     `GcDriver::acquire` answers `None` while it is. The driver entries take
     it: the VM's `execute`, which lends it to the loop it runs
     (`VmState::driver`); the tree-walker's run of a form, which keeps it
     in a local; both loaders' point B (`collect_if_pending`); and both
     loaders' collection before a library is parsed again after a read ran
     out of descriptors (`collect_for_loader`, #783, §6). An entry that finds
     it held runs beneath another driver, and is nested. One nested entry
     has a driver, lent: a load a load stub's `LoadLibraryAtCall` started
     runs its body loops (`execute_lent`) and its loader's collection
     (`collect_for_lent_loader`) with the dispatching loop's driver, which
     that instruction lends (4e.8b, #948).
   - **`NoGcScope`.** Every other entry into a loop is nested and passes no
     driver: the VM's `execute_nested` and `run_apply_proc`, the
     tree-walker's callback runs, and a form's run beneath another run. A
     nested entry runs under a `NoGcScope`, a guard that raises the
     `Mutator`'s `no_gc_depth` for its extent and opens K16's deferral window
     (§6); a VM nested loop also hides the driver of the loop it runs in. A
     collection runs only at depth 0, so a scope stops even the driver from
     collecting beneath it.
   - **By construction.** A nested trampoline or dispatch loop, but for the
     lent load's, defers whatever route reached it — a higher-order primitive,
     `eval`, quasiquote — rather than relying on someone having remembered to
     guard that route.

   Holders' guards cover Rust-side scopes that hold values across an
   evaluation call. A holder's guard (`GcDeferGuard::holding`) is a
   `NoGcScope` that also checks, in check builds, that no collection ran
   inside it:
   - library loading's `ParsedLibrary`, which holds a library's unevaluated
     body (`patina-runtime/src/library_loader.rs`) until it hands the body to
     the load's registry entry (#677). Its forms are TaggedValues no root
     provider can see until then.
   - each method of the tree-walker's detached `ApplyContext for Evaluator`.
     The VM's globals-swap window (`VmState::with_globals`) was one until
     #677 traced what it set aside, before #823 removed the swap, and a form
     being expanded while its
     imports load (`desugar_with_imports`) until #704: its forms are now
     values of the context the backend opens for the expansion
     (`NoGcScope::cross`), beneath which nothing collects. Since #677 only
     an `import` met inside a form loads there, a bare top-level one being
     loaded by the backend outside it.

   The tree-walker safe point additionally refuses to collect when
   `library_registry` is already mutably borrowed: rooting must walk it, and
   a partial root set is a use-after-free. Parsing needs no guard — safe
   points exist only inside the trampoline, so GC cannot fire mid-parse.

**Mutation: `Cx`, the brand and the funnel** (#703, `PRD/GC_PRD.md` §10 and
§11.3). The API of the crates outside core since #704, #706 and #707; the
trusted ones reach the `SharedHeap` too.

- **`Cx<'gc>`, the mutation and allocation context.** No method on it can
  collect. It is made in three ways:
  - by `GcDriver::mutate`, whose `&mut` borrow keeps the driver from reaching
    a safe point while the context lives;
  - by `NoGcScope::mutate`, beneath which nothing collects;
  - by a machine's call of a primitive that takes the context
    (`heap::cx::enter_call`, #706). It is `unsafe`, for the trusted crates:
    the machine vouches that the call is between its safe points, and that
    the argument words it hands over are live. A primitive that takes the
    context cannot call back, so it reaches no safe point, and a check
    build's assertion that no context lives at a collection backs the claim.
    An embedder's call through the tree-walker's detached `ApplyContext` is
    inside no step, so it opens a `NoGcScope` first.

  It reaches the heap by a plain reference, which nothing counts (§4.1), and
  its methods take `&Cx`, a read, a
  store and an allocation alike (5e.2, #1057), so what a read borrows, a
  symbol's name or a vector's view, can be held across an allocation. A
  primitive is still handed `&mut Cx`, and calls back into the program with
  it, so nothing it borrowed is held across the program's code. A context
  carries the interpreter's `Instance`: the command line,
  the features, the file system, the library query, and the current input,
  output and error ports (#618), which a port-less `display` reads with no
  borrow of the heap. The heap holds the interpreter's `Rc<Instance>`, so a
  boundary that holds the heap can make a context (#704).

  Each method is `#[inline]`, as most of the `Heap` accessors it wraps are:
  without it, every read a safe crate made was a call across crates. A walk
  over a whole form, made per expansion, runs in core under one borrow
  instead of as calls on the context: `Cx::rescope_identifiers`, the
  expander's scope flip and the desugarer's scope additions. Converted
  without either, the macros cost `macroprog` 3.3% in instructions (#704).
- **`Value<'gc>`, the brand.** A `#[repr(transparent)]` word with an
  invariant lifetime, the `mutate` call's. A value cannot leave the call, since
  the closure's result cannot name `'gc`, nor reach another context.
  - Immediates are made without a context.
  - A heap word becomes a value only through `Value::from_tagged`, which is
    `unsafe`, for the machines.
  - A value is neither `Send` nor `Sync`, so none sits in a `static`.

  `patina-core`'s compile-fail doctests hold all three rules: a value escaping
  `mutate`, a value used across a safe point, and a value in a `static`.
  `patina-macros`' holds one for the state it keeps: a compiler, whose
  literals are values, cannot outlive the context it compiles in (#704).
- **Crossing while the codemod converts** (`PRD/GC_PRD.md` §11.3). Code that
  still works in words calls code that takes a context: the backends and
  `eval`'s check call the desugarer, and the library loader the library
  parser. Their words cross as an embedder's do, each through an `Owned`
  handle read back with `Cx::held` (`NoGcScope::cross`), so no safe crate
  turns a word into a value. A caller that hands nothing in, as the parser's
  callers do, needs no handle: it opens a context with `NoGcScope::with_cx`,
  over the instance the heap holds, and what it reads leaves as words. Each
  crossing goes when its caller converts: the desugarer's into the macro
  expander went when it took a context (#704). Converted code reads a
  binding, a macro object among them, through the context
  (`Cx::resolve_with_scopes`), as it reads a heap object's field: an
  environment is traced with its bindings. A form's literals never cross:
  its `CoreExpr` holds them through its compilation's literal pool, and a
  context reads one as a value there (`LiteralPool::value`, §9.7).
- **The funnel.** `Cx::store(slot, v)` is the one way a value is written into
  a heap object: a pair's car or cdr, a vector's element, a cell, a record's
  field, a closure's free variable, a promise's box, a parameter's value.
  `store_range` and `fill_range` write a run of a vector's elements (C4), and
  `Fresh` takes the initializing stores into an object just made. The
  machines, which hold words, store through the same slots with
  `Heap::store`, or with `Heap::try_store` where their own check of the
  holder would repeat the funnel's: it writes nothing into a slot that does
  not exist and answers `false` (#708). Today's heap has no barrier
  (`BarrierKind::None`), so the funnel checks the holder and stores, as
  `Heap`'s mutators do. Stage 7's barrier and, under `threaded`,
  publication will go here, and #708 routes every store through it.
- **Coverage.** `Cx` has a method for each `Heap` method that the crates
  outside the machines call, 194 at #703, under the same name where its shape
  holds:
  - reads that handed out a reference into the heap answer owned
    (`get_bigint`, `get_exception`, `get_port`) or borrowed
    (`get_symbol_name`);
  - a vector's elements are read one at a time, copied, or through a view
    (`Cx::vector_elements`, `Heap::vector_elements`) that reads each as it
    is asked for. Nothing answers a `&[Value]` or `&[TaggedValue]` of
    them (5d.2, #1056): they are an object's words, which a store writes
    through a `HeapSlot`, and a shared context allows one while a reader
    holds its view, so such a slice would be undefined behaviour. A
    compile-fail doctest holds it;
  - so are a string's characters, one at a time (`string_char`), copied, or
    through a view (`Cx::string_chars`, `Heap::string_chars`), and nothing
    answers a `&[char]` or a `&str` of them (5d.3, #1056); and so are the
    several values of a `values` object (`Cx::values_elements`; 5d.5); and a
    bytevector's
    bytes, one at a time or copied, whole or a range (`bytevector_range`),
    with nothing that answers a `&[u8]`. Each rule has its compile-fail
    doctest;
  - records, parameters and promises are read and written as values: only
    core writes one (#708; an `Interior` held records'
    fields until 4g.6, #1024);
  - `string_fill`, `string_copy_chars` and `string_copy_from` write a string
    in place, and `bytevector_copy_from` a bytevector: the heap hands out no
    `&mut` into a vector, string or bytevector, and
    `vector_slice_mut`, `get_string_chars_mut` and `get_bytevector_mut`
    are gone (#708).
- **Checked.** Debug and `gc-check` builds count the live contexts on the
  carrier (`Mutator::live_cx`), and taking the heap whole
  (`HeapCell::exclusive`) asserts that none is live.

**Collections at a call (#639).** A collection at a call is the second way
in. A primitive that needs a collection at its own call — `(gc)`, and an
open that ran out of descriptors and collects before it tries again
(#607), `load`'s read of its file among them — answers `patina_primitives::Step::Collect { kind, state }`, and the
machine suspends the call and collects before the caller's next
instruction:

- **VM:** the primitive's step pushes `resume_stub`'s collecting variant,
  `CollectAtCall` / `ResumePrimitive` / `Return`, over the caller, which
  waits at the call's return pc. The frame holds the primitive's state, so a
  primitive that retries keeps its arguments rooted. `CollectAtCall` first
  clears the register the call's value goes to — a liveness map keeps a
  call's destination as a root from the call on, so until something is
  delivered there its old value would survive the collection — then
  collects, the collection's trace clearing each frame's dead registers
  (§5.2, #906), and leaves whether it collected for
  `ResumePrimitive`, which resumes the primitive and delivers its value.
- **Tree-walker:** the step becomes `StepResult::CollectAtCall` under the
  primitive's `ResumePrimitive` continuation, and the trampoline runs it at
  the top of its loop with that step and the run's entry expression as roots
  (`StepRoots`), then invokes the continuation with whether it collected.

**A read's idle collection (5e.6, #1057)** takes the same way in, though a
read is no resumable primitive: it is a plain one that takes the context, on
which every read's speed rests. Before it reads anything it asks
`Cx::idle_first` whether an idle collection is due and it would wait (§6). If
so it answers `EvalError::ContinuationEscape`, and the machine makes
`patina_primitives::call_again_step` of that: the same `Collect` step, its argument
list as the state, with `AtCall::Idle` for the kind. Resumed, the registry
calls the primitive again on that list, and `idle_first`, which has said yes
once, says no. `(notify-idle)` takes it too, by `Cx::idle_first_as_told`,
with no wait to ask about; its value is unspecified, whether or not one ran,
so that no program's answers depend on the GC's mode.

The ten reads and `notify-idle` are registered with `PrimClass::Transfer`,
§12's class for what may block, and `PrimitiveRegistry::may_suspend` tells a machine that such a
call may have to be suspended, as a resumable's may. The VM's
`CallPrimitive`, which goes to the handler directly, tests for the error on
its failing path alone. Where no machine runs the call (`apply_by_index`,
beneath a context), the read is called again at once, with no collection:
`idle_first` says yes only while a driver is out and no `NoGcScope` is open.

**A collection for room (5e.8, #1057)** takes that way too, for a call that
is about to make more than the heap's limit has room for (§6.5): the
primitive asks `Cx::room_for`, having changed nothing, and the step's kind
is `AtCall::Room`, never posted. A call may be put off for one reason and then
the other, a read that would wait and then has no room: each question says no
once it has had its collection. Where an interrupt gives the call up between
the two, as it can on the tree-walker, the count is cleared
(`Heap::call_given_up`), so that the next request has its own. These primitives keep `PrimClass::Leaf`, since
JIT code can leave such a call for the machine to make again
(`PRD/GC_PRD.md` §8, step 6); `may_suspend` reads the mark `sized` leaves.
The VM's captures are no registry primitives, and have a stub of their own
(`capture_stub`): it collects, and then calls the capturing procedure again by
a tail call, so that what is captured is the program's own stack.

**Loads at a call (#947).** The environment procedures (`environment`,
`null-environment`, `scheme-report-environment`) load their libraries the
same way, through a step only a built-in answers,
`patina_primitives::BuiltinStep::LoadLibrary { name, state }`. `Step` and
`TaggedStep`, which hosts may match, keep their four cases (Q2 (b) on #782):
the built-ins answer the workspace-internal superset `BuiltinStep`, kept in
the registry's side table and delivered through `ApplyContext::step_cx` like
every primitive's half. The primitive keeps its progress as data, the
namespace it builds in an environment specifier, the import sets still to
import as a list, and is resumed with the library, or with the error its load
failed with, which `scheme-report-environment` reads as an optional library's
absence:

- **VM:** the step pushes `load_stub`, a variant of the resume stubs'
  layout: `LoadLibraryAtCall` / `ResumePrimitive` / `Return`. The
  instruction runs the machine's loader (`vm_load_library`) across a
  re-entry boundary, and leaves the outcome on `VmState::pending_load` for
  `ResumePrimitive`, which resumes the primitive with it
  (`PrimitiveRegistry::resume_loaded`). It clears nothing of the caller's,
  unlike `CollectAtCall`. It delivers only into the frame that holds the
  load's own in-flight mark, and holds nothing of the heap's across the load:
  the primitive's state is in the stub frame, where a body that failed leaves
  it too, and a load whose frame a re-entered continuation displaced finishes
  nothing (#981; until then a handle held the state for it, #948).
  `pending_load` holds a library, which the library registry keeps, or an
  error, which holds no value, so nothing about it rests on where the safe
  points are. Since 4e.8b the instruction lends the load the dispatching
  loop's driver (below).
- **Tree-walker:** the step becomes `StepResult::LoadAtCall` under the
  primitive's `ResumePrimitive` continuation, and the trampoline runs the load
  at the top of its loop, with the step's stacks as the load's dynamic
  environment, then resumes the primitive. The load runs under
  `GcDeferGuard::holding`, until `resume_loaded` has taken the state, since
  the step's state, continuation and stacks are in Rust locals across it.
  That guard is the whole deferral: the tree-walker's loader hands each body
  to its registry entry, which drops the `ParsedLibrary`'s guard before the
  body runs, and a `Form` trampoline the load starts takes the driver where
  it finds it free.

**The VM's load collects (4e.8b, #948).** Q3's ruling on #782 lets one
nested loop collect, the one a stub frame's own load instruction starts, at
dispatch level, with the driver lent through a value only that instruction
can make. `LoadLibraryAtCall` takes the dispatching loop's driver into a
`LentDriver` (`vm_state::lend_for_load`, its one caller the instruction's
`load_at_call`, which a scan in `reentry_lint_control.rs` holds), and hands
it to the machine's loader, whose body forms run on `execute_lent` loops
(`LoopDriver::Lent`) that install it for their polls and give it back when
they end, however they end; it goes back to the dispatching loop when the
load returns, errs or escapes, and a panic drops it back to the carrier.
The loads of the libraries the body imports are lent it too (step 1 of the
loader), being the same instruction's load beneath no context or cross; an
import met inside a body form is expanded beneath the form's cross and lent
nothing (point C). A dispatching loop with no driver, a nested one's, has
none to lend, and the load stays deferred beneath its scope. In a check
build the lend asserts what makes it sound: the stub frame on top at the pc
past its load instruction, whose map keeps every register; nothing in
`scratch_args`, no parked escape or transfer; no `AssertNoGc` window open;
and the dispatching loop's running code the stub's. What each Rust frame
between the dispatching loop and the lent loop holds across a collection:

| frame | holds | kept by |
|---|---|---|
| `dispatch_loop`, `run_bytecode` | nothing of its own: the loop gave the machine back before it (`Running::outside`); the stub's instruction and the frame's base | `resume_codes[LOAD]`, a traced root for the machine's life, and the stub frame's code word; stub bodies are never released |
| `load_at_call` | the name, as strings | no value |
| `across_reentry` | boundary ids | no value |
| `vm_load_library`, `vm_evaluate_parsed_library` | the registry's `Rc`s, `lib_env`, the body's later forms | the load's registry entry (`hand_to`); with the new expander the forms are behind handles (§9.11) |
| `run_loop_until` (lent) | the outer loop's running code | `resume_codes[LOAD]`: it is always the load stub's descriptor (asserted) |
| the lent loop's form | its unit, its literals | the code store, its frame (`load_unit` before the run) |

A collection a lent load's body asks for at its call (`(gc)`,
`Step::Collect`) runs in `CollectAtCall` with the lent driver at depth 0, and
a read that ran out of descriptors in a lent load collects with it and
parses again. A post the lent load could not service (beneath a cross) is
serviced at its next poll or the outer loop's. The probe of K16, a library
body allocating 2 M 16-element vectors loaded through `environment`
(`nested-churn` in the GBS `probes` set, and the steady lane's
`nested-churn` row), measured on the release build (2026-12-01, base
5b4492e7 against the branch): the VM from 1 collection, a
`deferral-max-bytes` of 304,054,326 and a peak footprint of 313 MB to 36
collections, 181,824 and 15 MB; the tree-walker unchanged, 1 collection,
304,055,377 and 313 MB. `libload-point-c` and the comparator test
(`collection_inside_a_comparator_that_rust_calls`) still defer.

**The tree-walker's load stays deferred for good** (the owner's ruling of
2026-12-01 on #977's Q3): its step holds the primitive's state, its
continuation and its stacks in Rust locals across the load, under
`GcDeferGuard::holding`, and 4e.8b roots none of them. It collects between
the loads of one call, not inside a load, so a call with one library keeps
K16's window through `environment` (one collection, about 290 MiB on the
2 M-vector probe). Between the loads of one call the backends differ, as
intended.
The tree-walker runs each `LoadAtCall` step at the top of its trampoline,
after the loop's poll, so that poll is a new safe point before each load of a
call, with the step, which holds the primitive's state, rooted (`StepRoots`):
a call with several libraries collects between them, where it collected only
after the primitive returned when the loads ran beneath its context (three
libraries each churning about 16 MB in their bodies, loaded by one
`environment` call: 3 collections where 1, deferred-collections 0). The VM
has no safe point between `ResumePrimitive` going round and the next
`LoadLibraryAtCall`, but since 4e.8b each load collects inside its own body,
so its windows are each library's body's at most.
A continuation captured in the library's body and re-entered after the load
finds the load still in flight in the stub frame it carries, and the
primitive is resumed with the library, so that the call returns again (#981,
`docs/VM_RUNTIME.md` §4.5); what was left of the body is #779's part 2. The
frame holds that load's state, a vector nothing writes again, so the
continuation keeps it alive and as it was.

Both go through `GcController::collect_at_call` with the running loop's
driver, a poll site like a safe point. The loaders' collection after a read
ran out of descriptors (§6) calls it too, outside any loop, with the driver
it takes. It asserts that no `AssertNoGc` scope
is open, and collects only at depth 0, in every mode, `PATINA_GC=0` included,
but `PATINA_GC=null`, where it declines and posts nothing.
A nested loop with no driver posts through `GcController::post_at_call`; a
lent load's loop has the lent driver, and collects.
Anywhere else it posts the collection (`Heap::defer_collection`), which the
next safe point that may collect runs, and counts it in
`deferred-collections`; so does a collection whose roots are unavailable (a
library load holding the registry).

`ephemerons.rs` breaks a dead key right after `(gc)` on both backends:

- in head and tail position, as an argument, in both `dynamic-wind` thunks,
  and in a `guard` clause;
- with `gc` itself as a control primitive's thunk, in head position and as a
  value. That covers both `dynamic-wind` thunks, run by the extent's own exit
  and by a jump's or an abort's travel. It also covers the before thunk a
  resumed composable capture runs again, `with-exception-handler`'s thunk, a
  prompt's body, and `call-with-values`' producer;
- in code that `eval`, `load`, a parameter's converter, or a continuation
  re-entered twice runs.

It runs each again with every safe point's collection turned off
(`Heap::set_skip_safe_points`, a `test-support` switch), where only a
collection at the call can break the key. More tests pin what a procedure
keeps while it waits for a call. On both backends it keeps no value that was
dropped: on the VM the register that waits for the value holds nothing,
whatever kind of call it waits at (#1410), and on the tree-walker the value of
an expression that is not its body's last is given no name in the environment
(#640, `CpsExprKind::LetCont`'s `param`). On the VM alone it keeps no variable
after its last use, and nothing at all after a tail call; the tree-walker's
environment keeps a variable until the procedure returns.

**Known limitation (accepted for good, bounded by K16):** a long-running
nested execution — a higher-order primitive's callback run through
`apply_in`, an `eval` or `load` whose expansion loads a library with a large
body, a host primitive's call back into the program — cannot collect until
it returns to a loop that may. (`map` and the other procedures that call
back are Scheme now and run on the machine's own loop, so they no longer
nest.) `PRD/ARCHIVE/GC_STAGE5_PRD.md` named rooting the re-entrancy boundary
and letting nested loops collect as the mitigation (its priority 2); the
owner's ruling on 4e's Q3 (2026-11-28, #782) narrowed it to one loop, the one
a VM stub frame's load instruction starts at dispatch level, with a driver
only that instruction can lend (#948), which 4e.8b built on the VM; the
tree-walker's load at a call stays deferred (the owner's ruling of
2026-12-01). Every other nested execution stays deferred, and K16 of
`PRD/GC_PRD.md` bounds the windows (§11.3).

**Backend coexistence:** both backends share one `SharedHeap` in mixed
scenarios. The rule generalizes: the run that holds the carrier's driver
owns the safe point; any nested execution (either backend) runs under a
`NoGcScope` and never collects, with the one exception 4e.8b made, a loop a
VM load stub's `LoadLibraryAtCall` starts at dispatch level, with the
driver it lends (#948).
This replaces P6's blunter "GC runs only from the VM driver" rule.

**Asserted, not only argued (#624).** Until #624 the protocol above was held
by comments. Each part is now checked in check builds (`heap::GC_CHECK`:
debug, or release with `gc-check`). A plain release build compiles none of
these checks except the defer balance, which every build checks.

- *A collection runs at depth 0.* `GcController::collect`, which every
  collection passes through, asserts that no `NoGcScope` is open (#702).
  Every path into it asks the depth first; the assertion catches one that
  does not, and zeal reaches it at every poll site.
- *A holder sees no collection.* A Rust scope or value that keeps heap values
  across a call that can evaluate takes `GcDeferGuard::holding`:
  `ParsedLibrary` (whose constructor now requires the heap, so it cannot be
  built without its guard); the VM's `PrimitiveCall`, which keeps the prompts
  and extents of a primitive's call while the primitive calls back (#1610);
  `VmState::with_globals` too, until #677, and
  `Desugarer::desugar_with_imports` until #704, whose expansion's values are
  now a context's, which no collection may see either: a collection with a
  context live panics in check builds (#703). The guard records the heap's
  collection count, and its drop panics if the count moved. Its scope keeps
  every collection out of its extent, a lent load's included: since 4e.8b
  the loop a stub frame's load instruction starts may collect (#948), but a
  lent loop beneath an open scope collects nothing, since collection runs
  only at depth 0, so the guard cannot fire. The load stub keeps its own
  state in its frame (§7, "Loads at a call"). It does not reach the values a
  primitive holds across `ApplyContext::apply_in`, which takes no guard of its
  own: they are its context's, and nothing beneath a context collects.
- *The scopes' balance* (`Carrier::exit_no_gc`) is an `assert!` in **every**
  build: in release an underflow would wrap the depth and end collection with
  no report.
- *No-collection windows.* A stretch whose soundness rests on reaching no safe
  point, rather than on a root, is covered by an `AssertNoGc` scope: a depth
  counter on the heap. Every dispatch loop and trampoline checks at its poll
  that no scope is open (`AssertNoGcCount::assert_none_open`), before
  `maybe_collect` and on every iteration, nested or not. The VM's `poll`,
  which every poll inside an instruction goes through (a closure's entry,
  the tail paths, a generic call's return), checks first, before it asks
  whether anything is posted, so a window opened and closed inside one
  instruction with a poll between panics even where nothing would have
  collected (#864; a poll with nothing posted and no driver held panics in
  a window, `vm_state::tests::a_poll_that_would_do_nothing_panics_in_a_window`);
  the loop's check on each iteration runs before the instruction and could
  not see it. The count is cached on `VmState`, and empty in a plain
  release build. Inside `safe_point` the check would almost never run,
  since it returns at once unless a collection is pending and the loop
  holds the driver. The VM's windows:
  - a continuation's capture, from its extents' vectors, which are in Rust
    alone until its object holds them, through the object's allocation
    (`VmState::capture_full`, `capture_delimited`, and the abort's landing
    and `exit`'s target, built with `alloc_vm_continuation`), to the write
    of the object where the capture site writes it or hands it to a jump
    (`CaptureComposable`, `abort_to_prompt`, `exit`). An abort captures
    nothing since #1029: its window holds the handler it calls, the default
    handler's procedure where it allocates one for a `#f` handler, and the
    values, or a list of them that it allocates where there are neither one
    nor two or the handler is the default, until its stub frame holds them. `call/cc` and
    `call-with-composable-continuation` (#1029) hand the object to their
    procedure instead, and a higher-order primitive may poll
    in a nested loop before it stores it, so from the allocation on the
    object is covered by the deferral rule (no *collecting* safe point), not
    by a window. Allocation itself polls nowhere. Until 4e.5 (#945) two
    windows more sat inside these, in `alloc_vm_continuation` and
    `alloc_vm_delimited_continuation`, over the handle's allocation and the
    weak store's entry, which no safe point could see apart;
  - an invoke, from where its handle and value leave the machine's roots,
    or from before the value is built, to the copy-back of the stack, or
    to the write of its operands into the next step's stub
    (`step_wind_jump`, `invoke_delimited`). A full continuation's head is
    read inside the window; a delimited one's just before it, while the
    handle is still where the caller found it. The head is a `Copy` value
    that holds the extents' vectors, which only the object holds. The window
    is handed by value to `push_wind_step` / `push_invoke_step`, which drop
    it once the stub holds the operands and before they call the thunk,
    which may run a nested loop, holding nothing of the continuation across
    the call: the next step reads its words again through the stub's
    register. The identity continuation hands it back to the caller, which
    drops it once it has placed the value;
  - the composable invoke's freed stub window (#172, `ResumeComposableInvoke`);
  - `ResumeWindJump`'s step, from the stub's reads of the target and value
    to the end of `step_wind_jump`: the target's head, which the step holds,
    and on arrival the value from the restore to its delivery. The target
    and value themselves stay in the stub's window, which stays for the
    whole travel (#714); until then `finish_wind_step` popped the stub and
    kept its window on the register stack as their only root, outside every
    frame's window (#156);
  - a unit from its load to its frame's push (S1, #836): until a frame holds
    the unit's code, nothing roots its descriptors — the code store holds
    them weakly — and a collection would free them and let the unit go, and
    with it the placeholders its table linked at load, which only the table
    the descriptors hold traces (#943). `load_unit` opens the window before
    the store takes the unit, links the table inside it, and answers the
    unit as a `LoadedUnit`, its id and its top descriptor, with the window;
    `execute` and `execute_nested` drop it once
    `push_frame` has given the frame the unit's code, before the run polls
    (`push_top_frame`, which both call, and which allocates nothing);
  - an `eval`'s unit from its load to the `CALLEE` write (S2, #836):
    `eval_closure` answers `EvalCallee { callee, window }`, the unit's top
    descriptor, which the stub enters with no closure (#943), and the
    unit's window still open over it, carried across `across_reentry` and
    in `StubWork::Call`'s `eval`, and `set_suspension` drops it once the
    descriptor is in the stub frame's `CALLEE` register. The
    window opens and closes inside one instruction, so only the poll's own
    check (#864) would see a poll added inside it.

  Neither of the last two has a poll in it, so one closed early would go
  unseen: `gc_protocol.rs`' extent controls have patina-vm's test-only
  switch (`test_support::PollInWindow`) make the poll's check at the last
  point each covers, just before `push_top_frame`'s push, which a program
  form and a host namespace's form reach through `execute` and a library
  body form a running form loads reaches through `execute_nested`, each
  with a control of its own, and just before the `CALLEE` write, and
  expect the panic.
- *Collector entry points are crate-private.* `MajorGc`,
  `run_major`, `Heap::sweep_after_epilogue` and
  `GcController::collect` cannot be named outside `patina-core`, so
  `safe_point` and `collect_at_call`, each with the carrier's `GcDriver`,
  are the only ways to collect. `patina-gc`'s `Collector<M>` (5a.3) is
  public, but it names a contract: a collector collects a heap only when
  that heap's owner calls it, and core calls its own only from
  `GcController::collect`, under the driver. That, not the trait's name, is
  what keeps #624 (D18 on #1053). `heap::gc::collect_for_tests`
  (`#[doc(hidden)]`) serves unit tests that drive the collector against
  hand-built state; it is compiled only with `patina-core`'s `test-support`
  feature, which only the dev-dependencies of `patina-vm`,
  `patina-tree-walker`, `patina-runtime` and `patina-tests` enable, so no
  build that ships contains it.

The positive controls make each check panic on purpose:
`patina-core`'s `heap::gc::tests::protocol` (depth, holder, balance and poll)
and `crates/patina-tests/tests/gc_protocol.rs` (a poll inside a window, on each
backend, and on the VM a poll inside the instruction that opened the window:
a host primitive called with `apply` opens it and posts an interrupt, and
the call's return polls, #864; and one at the last point each of the VM's
load windows covers, #836). CI's release GC lane runs them on its
`gc-check` build, and runs the balance control once more in the plain
release build, the one build where only that check is compiled in. One test
shows the deferral itself is load-bearing, on both backends:
`gc_shared_tests!`'s
`collection_inside_a_comparator_that_rust_calls`, whose
comparator calls `(gc)` while a host's `member`, `(test from-rust)`'s, holds a
list only its Rust locals reach. With the nested loops' deferral disabled,
it fails on both. Until #784 `parameterize` over a procedure a program wrote
was a second, while `%parameterize-swap!` called it from Rust and held its
old value; that loop is Scheme now, which the swap has the machine call
(#817), and whose setter's `(gc)` collects at its call
(`a_collection_in_a_parameter_like_setter_runs_at_its_call`).

**Rooted, not argued: a form's code before anything traces it (#869).**
Between a form's compilation and the point where a root reaches its code,
the code is a Rust value that holds heap words and that nothing traces. No
safe point falls in these stretches, but rather than assert that, each is
rooted by the form's literal pool, whose registration keeps the words its
entries name, the same words the code copied:

- *VM, compile to load.* `load_unit` takes the pool with the code, and
  drops it once the unit's descriptors hold its constants, which nothing
  roots until a frame or a closure holds them but the unit's window (S1
  above) covers, before the form runs. Every site that compiles a form and runs it
  (the backend's `eval_datum` and `call_procedure`, both library loaders'
  body forms, and `compile_for_eval`'s two callers, `vm_eval_expr` and
  `eval_closure`, to which it answers the pool with the code) hands it its
  pool, so none can let the pool go in the window. Code compiled and never
  loaded (`disasm_source`, the compiler's tests) keeps its pool while
  anything reads its constants.
- *Tree-walker, transform to run.* `eval_in_env_with` takes the pool with
  the CPS tree, and drops it once the run returns; `eval_cps` and
  `eval_cps_with` hand it theirs. The tree is a Rust local until the run's
  first safe point roots it as `StepRoots`' `expr` and step. The pool's
  entries are the tree's own words, so it keeps nothing the run does not.
- *Tree-walker, a `Step::Eval`.* `eval_step` answers the eval'd tree, which
  becomes the running trampoline's next step and is rooted at its next safe
  point; there is no point where this tree's run returns. So the pool is
  retired (`Evaluator::retire_pool`), to a slot on the heap's `Instance`
  rather than the evaluator, where a field of its own cost the tree-walker
  1–2% in cycles at the same instructions. Nothing runs between
  `eval_step`'s return and the trampoline's `current_step = step` but that
  hand-over, so a later retirement finds the earlier step already taken, and
  replaces the earlier pool: at most one pool is retired, however long a loop
  of `eval`s runs without collecting (`step_evals_retire_at_most_one_pool`).
  The retired pool is also released as each collection the driver runs
  begins, at a safe point or at a call, before it marks, since that
  collection roots the loop's step, so the pool keeps nothing through it
  (`an_evald_datum_is_let_go_of_by_the_next_collection` at a call,
  `an_evald_datum_is_let_go_of_by_the_next_safe_point_collection` at a safe
  point); and when any run returns, nested or not, `Ok` or `Err`
  (`run_trampoline`, after the loop), which comes after the step was
  taken. So the loop's fast path does
  nothing new. A nested trampoline has no driver (#702) and collects
  nothing, so a pool retired under one is never released by a collection
  before its step is taken, and no collection runs until the outer driver's
  next safe point, by which time the nested run's tree is gone or held by
  closures and continuations, which trace it. The driver's two collections
  outside a run, `collect_if_pending` at a library load's end and
  `collect_for_loader`, do not release it: each takes the driver only where
  no trampoline holds it, after every run has released the slot as it
  returned.

Each window has a test that collects inside it with the machine's own roots
and the heap's registered ones, and fails in debug and release `gc-check`
builds when the pool goes before the collection, where it went before #869
(`a_forms_pool_keeps_its_literals_until_its_code_is_loaded`,
`a_forms_pool_keeps_its_literals_until_its_run_returns`,
`a_step_evals_pool_outlives_the_step_it_makes`). The first two hand their
pools to `load_unit` and `eval_in_env_with`, the functions every site goes
through, and the third hands `resumable_step` a `Step::Eval` as the `eval`
primitive answers one, and collects before the trampoline takes the step; what
holds each site to the order is that the function takes the pool, not a
test of the site. `PATINA_GC_STRESS` and zeal collect only at poll sites,
and none of these stretches has one, so no lane would see a window
reopen.

**Review rule.** A comment that argues "no safe point here" comes with an
`AssertNoGc` at the same lines (AGENTS.md). An argued window with no scope is a
missing assertion.

**Every Rust re-entry carries its reason (#622).** A Rust call that reaches a
driver loop can collect, and nothing in its type says so. The workspace
`clippy.toml` lists each such entry under `disallowed-methods`:
`ApplyContext::apply_proc` and `eval_expr`, and `run_synchronously`; the VM's `execute`, `execute_nested`,
`run_loop_until` and `across_reentry`, and its library loading; the
tree-walker's `run_trampoline`, every function that starts one (`eval_cps`,
`CpsEvaluator::eval_in_env`, `apply_from_direct_with`, `eval_expr`, `eval_core`,
`Evaluator::apply` and their wrappers; the VM routes every nested run through
`across_reentry`, the tree-walker has no such boundary), its library loading,
and `eval`'s expansion (`expand_for_eval`, `eval_step`), which loads the
libraries a datum imports while `resumable_step` holds a primitive's state and
the step's stacks; `Backend::eval_in` and `call_owned` (#839); `Interpreter::eval_*` and `call` (#710), and the historical
`Pipeline` trait's two; and the frame constructors,
`Environment::child_frame` and `for_temporaries` (#681), since an environment
built with one is reachable from no root unless its caller makes it so
(#620). A host's is a host namespace held by an `OwnedEnvironment`
(`Interpreter::new_environment`), and a host namespace is made only held (`Heap::new_host_namespace`,
the owner's ruling (a) of 2026-11-07 on #835's question 4), so no
constructor of one is public. Only the frame constructors are
listed, as #622 scoped it: a namespace from `with_heap`, the one public
namespace constructor since #834's heap threading, that is held across a
re-entry is named in that call's reason instead (the loaders' `lib_env`). A
call made beneath a context is not listed: a higher-order primitive's
`ApplyContext::apply_in` and `load_scheme_library` take its context, so it
holds only values of it across them, which the brand covers, and no borrow of
it (#709); and nothing beneath a context collects (#707). Every call outside
the exempt crates carries
`#[expect(clippy::disallowed_methods, reason = "…")]` on the narrowest `let`,
match arm or statement around it (a tail call bound in a `let`, which
`let_and_return` then leaves alone; the function only for a wrapper whose one
statement is the call), saying what the frame holds across the call and why
that is safe:

- it holds nothing it reads after the call: a wrapper, or a call whose
  arguments move into the run, which roots them;
- a root reaches what it holds: a library being loaded is rooted by its
  registry entry (#677), the program's environment by the machine's
  `globals`, which a load no longer swaps (#823), a host namespace by its
  `OwnedEnvironment`, and a specifier's namespace by its object; and the
  records the code uses by its unit, which its frame, a marked closure or
  the running code reports (#836). No reason rests on a frame's closure
  holding an environment: no closure holds one;
- a guard on the data defers collection: `ParsedLibrary` holds
  `GcDeferGuard::holding` until a loader hands its body over, as every
  loader does since 4e.8b, and an expansion's data are values of the
  context it runs in (`NoGcScope::cross`);
- the state is in the machine: a frame it pushed, `Step::Call` and
  `resume_stub`;
- the call runs on a nested loop that defers: every `apply_proc` a primitive
  makes from a machine's dispatch, which only a host's does since #1503. What
  defers it is the entry, not the route: the loop is entered with no driver
  (the VM's `run_apply_proc` and `execute_nested`, the tree-walker's
  `Callback` trampolines and a `Form` run that finds the driver held), so it
  opens a `NoGcScope` for its extent, and on the VM hides the dispatching
  loop's driver; a collection needs the driver and depth 0. That stays so
  since 4e.8b, which lends a driver only to the loops of the load a VM load
  stub's `LoadLibraryAtCall` starts, at dispatch level (#948; their sites'
  reasons carry `[stub-lent]` beside `[may-collect]`); a stub frame inside a
  nested loop has none to lend. The
  tree-walker's detached `ApplyContext for Evaluator`, which an embedder
  reaches through `Interpreter::evaluator()` with no loop above it, defers
  the same calls with a holder's guard in each of its methods, and so covers
  `run_synchronously`, which only it and an embedder's own context reach;
- a handle roots it (§5.3): `Interpreter::run_forms` holds the last form's
  value in one across the next form.

Three sites were none of these, and all three are closed.
`Interpreter::run_forms` held the last form's value unrooted across the next
form, returning it stale whenever every later form failed, on any
continue-on-error entry, until it held it by a handle (#605). Two others were
closed when this list was drawn up: the detached
context ran an outermost trampoline beneath a primitive's Rust frame, which
collected what the primitive held (`gc_tree_walker.rs` has the case), and the
tree-walker's `-extras.scm` step ran a Rust-defined library's extras file,
found on any search path, on an outermost trampoline while an environment no
root reached held its definitions; no such file shipped, and the VM never had
the step, which is gone.

`expect` rather than `allow`: it fails clippy once its lint stops firing, so
an entry that stops matching anything fails the build, and so does a
misspelled one, crate name included, which clippy otherwise skips without a
word. `crates/patina-interpreter/src/reentry_lint_control.rs` matches every
entry that crate can name, and each private entry is matched by its own call
sites. `patina-tests` and `patina-repl` allow the lint through `[lints]` in
their `Cargo.toml` (the REPL's standard-input driver, a second
`Interpreter::run_forms`, keeps an `expect` of its own, which overrides the
crate's allow), and the test and example targets of other crates through
a crate-level `allow`, `patina-core`'s unit tests (`cfg(test)`) among them;
the core's own code is linted like any other crate's.

The reasons are the holder inventory the redesign walks: stage 2 opens loading
points A, B and D once every loading site is rooted, guarded on its data or
held in the machine, and stage 4e lets one nested loop collect, the one a
stub frame's load instruction starts, with the driver lent through a type
only that instruction can make; every other `apply_proc`, `eval_expr`,
library load and `across_reentry` site stays deferred for good, bounded by
K16 (`PRD/GC_PRD.md` §11.3, §19; Q3 on #782, the owner's ruling of
2026-11-28). The audit of 4e.8a (#948) checked every site's reason against
what defers it, and re-argued the ones that rested on "a nested loop never
collects" so that each names the mechanism that still defers it once that
loop collects: a loop entered with no driver, a context, a holder's guard.
Each reason now opens with tags from a closed list naming what keeps the
site sound (`may-collect`, `wrapper`, `holds-nothing`, `rooted`, `machine`,
`guarded`, `cx`, `no-driver`, `stub-lent`, `test`), and
`reentry_lint_control.rs` pins how many sites carry each; it refuses
`may-collect` beside a deferral, `wrapper` beside any other tag, `stub-lent`
without `may-collect` (#948), an `expect` with no reason, a naming of the lint
outside one (an `allow`, a crate-level or `cfg_attr` attribute, however
spaced, or under its old name `clippy::disallowed_method`), an `allow` or
`expect` of a group that holds the lint (`clippy::style`, `clippy::all`,
rustc's `warnings`) in any attribute, and the same in a `[lints]` table of the
workspace's or a crate's `Cargo.toml`, where
only the exempt crates may allow the lint by name, so a site added or
re-argued moves a count on purpose. The scan reads text: it does not see a
lint level passed on the command line (`-A`), nor `RUSTFLAGS`.

`std::thread_local` is under `disallowed-macros` (C9, `PRD/GC_PRD.md` §18.6).
Clippy takes that lint only at a crate root: an `expect` on the invocation is
an unused attribute, and one on the enclosing module, inner or outer, is
unfulfilled while the lint still fires (measured with the pinned 1.97.1). So
each crate that has one lists its statics, with what they hold, in a
crate-root `expect`, a departure from #622, which asked for one on each
invocation's module. That `expect` is fulfilled by every later invocation in
the crate too, so the lint alone would pass a new one; a test in
`crates/patina-interpreter/src/reentry_lint_control.rs` reads each crate's
sources and fails when the statics they declare differ from the ones its
crate root names. The rest of C9 is in §9.8.

**Where `unsafe` code may be (#698).** Unsafe heap access is confined to
`patina-core`, `patina-vm` and `patina-tree-walker`, the trusted island of
`PRD/GC_PRD.md` §11.3, and to `patina-gc` (5a.2, #1053), whose `unsafe`
is `HeapSlot`'s (a slice of words viewed as slots and a slot made at an
address against the reservation's base; the plain build's cast of a
`Cell<u64>` to a slot, 5a.3's PR 4a, went at 5a.12a's PR 4) and the
reservation's: the libc
mappings behind `VirtualMemory` (`vm.rs`: `mmap`, `madvise`, `munmap`,
`sysconf`), the allocator calls of its `VecBacked`, and `Reservation`'s
address arithmetic, decommit and release; `HeapTable`'s unguarded read
(`with_unguarded`, moved from core with the table at 5a.3's PR 4c); the
memory budget's readings
of the machine (`budget.rs`: `sysctlbyname`, `sysconf`, `getrlimit`,
5a.3); the remote post's reach through a pointer to the `Mutator`'s two
atomic words (`Mutator::post_remote_at`, moved from core at 5a.3), and the
`unsafe fn` that lends the embedder its words (`embedder_words`);
`MutatorSet`'s registry of `Mutator` addresses (its `unsafe fn register`,
whose caller keeps the `Mutator` alive and at its address, and the reads
through those addresses in `mutators()`, 5a.3's PR 5); the
views of bytes as `MetaByte`s; and the carve's `Regions`, which makes
every reference into a carved reservation (metadata bytes, block
entries, slots), each to a cell, after a bounds check, from the
reservation's base (5a.5); and later to the JIT crate.
`VirtualMemory` is an unsafe trait, since unsafe code relies on what a
region is, and so are the layout's `ObjectModel`, whose table the
collector will trust to describe every object of a heap, and `RawBits`,
whose types never hold a heap value (5a.4). `declare_layouts!` writes a
model's `unsafe impl ObjectModel`, and its checks cover the table's
structure only. Three things in a declaration are promises they cannot
test: each word's role (a word declared `fixnum`, `host` or `link` is never
traced, yet is a `HeapSlot` that a safe store can fill with a reference),
`never_barrier: true` (only initializing stores write the kind), and any
`RawBits` impl a raw word's type rests on.
The `unsafe_code` lint does not report inside another crate's macro, so
the macro's own `unsafe impl` marks nothing in the declarer's crate (a
crate that forbids `unsafe` code could invoke it, measured on the pinned
toolchain). So the declarer makes the promises itself, beside the
declaration, as an `unsafe impl patina_gc::LayoutPromise for Model {}`
with a `// SAFETY:` comment saying why each holds (T2-C (a′) on #1053,
the owner's ruling of 2026-12-15): `ObjectModel` requires it as a
supertrait, so a declaration without it does not compile, and the
`unsafe_code` lint and clippy's `undocumented_unsafe_blocks` see it in the
declarer's code. Core's is in `heap/layouts.rs`. `patina-gc`'s `SlotVisitor<M>` is an unsafe trait
too (5a.3: core's since PR 4a, D3b (a), and `patina-gc`'s, generic over the
model, since PR 4b, with core's alias over it), whose three clauses (§4.1)
the VM's unchecked read of a frame's code word and its frame walk's raw
heap pointer rest on: the marker and every test visitor are `unsafe impl`s
of it, each with a `// SAFETY:` comment, and a test visitor that stores a
word other than the one a slot held says why nothing reads it. A model's
`WalkState` and core's `Trace` stay safe traits: nothing unsafe reads the
walk state today, and whether they become unsafe, once words are addresses
and completeness is soundness, goes with stage 5b (decision 13 on #1053).
`RootProvider<M>` is an unsafe trait of `patina-gc`'s too since PR 4c,
with four clauses (§4.1: completeness, its own values, the lend,
readiness), whose first two rest on the traces a provider reports through,
safe as said. Every provider is an `unsafe impl RootProvider<CoreModel>`
with a `// SAFETY:` comment, in core, the VM and the tree-walker, which
`undocumented_unsafe_blocks` requires of an `unsafe impl` as of a block.
A crate that forbids unsafe code roots what it owns through core's
adapter, `WeakRoots<T>` (Q3 (a) on #1053), which carries the impl and
reports what `T`'s `Trace` reports: the runtime's library registry does,
and the runtime keeps its `#![forbid(unsafe_code)]`.
`Collector<M>` is an unsafe trait of `patina-gc`'s since PR 5, whose
`# Safety` (PRD §14) is `PRD/GC_PRD.md` §9.9's order, the roots view traced whole and kept
by nothing past the call, the lent walk state, the obligations table, only
cell or atomic `Mutator` words written, allocation that never collects,
and pins that hold. Before 5a.8 only a test collector implements it. Its
receivers follow T2-13a (a): `collect` alone takes `&mut self`, which a
`compile_fail` doctest pins (a call through `&C`, E0596, beside its twin
through `&mut C`). `collect` is a safe fn (Q2 (a) on #1053): every safe
`patina-gc` method that reaches heap memory at an address (`Regions`'
slot, meta, block-meta and entry accessors) checks it against a reservation
that stays mapped while borrowed and answers a cell valid for any bits, so
a freed word reads as some value. A wrong roots view can then break only
code that trusts the collector's answers, the embedder's and the
collector's own, whose marking must stay sound when it is shown a freed
object's word; and core reaches its collector only through the driver's
`safe_point` and `collect_at_call`.
`ObjectModel::drain_walks` is provided, delegating to the walk state's
drain, and is never overridden; only `declare_layouts!` implements the
model, and it does not. Safe code can still make a word of its own
bits and report it (`Word::from_raw` and a safe `Trace`, which a root
provider may report through, unsafe trait though it is); the marker accepts it without undefined
behaviour, since it checks that an address is an object's start before it
reads one (`Regions::object_start`), so it is a logic error. Core's `unsafe` blocks are libc calls (the OS readings, the
interrupt's signal), the interrupt cell's remote post through the
carrier's pointer (`InterruptCell::post`, which calls patina-gc's
`Mutator::post_remote_at`), the carrier's one call of `embedder_words`
(D8 (b)), the branding of a raw word or slice as a `Value`,
the code store's boxed bodies, the unguarded table reads (through
`HeapTable::with_unguarded`, patina-gc's since 5a.3, a hidden `pub unsafe
fn`, whose own block moved there with it), the unchecked
read of a descriptor's parts, and `TaggedValue::from_word`, crate-private, by which
the marker and core's test visitors take a reported word back as a value; the VM's reach `VmState` through
`VmApplyContext`'s raw pointer, read code bodies, constants and link tables
by address, and write frames into the register stack's reservation; the
tree-walker's brand words. In these three crates and `patina-gc` an `unsafe` block without a
`// SAFETY:` comment fails clippy (`undocumented_unsafe_blocks`), and an
unsafe operation in an `unsafe fn` needs a block of its own
(`unsafe_op_in_unsafe_fn`), both set in each crate's `Cargo.toml` (#1053).
At stage 5a's end (`a9867ae4`, 2026-12-18) the four crates hold 97 `unsafe`
blocks in `patina-gc`, 86 in core, 35 in the VM and 9 in the tree-walker
(counted as `unsafe {` in each crate's `src`, test modules included), and
every other crate but the test crate `patina-tests` carries
`#![forbid(unsafe_code)]`.
The crates that reach
the heap only through these carry `#![forbid(unsafe_code)]` at their roots:
`patina-primitives`, `patina-frontend`, `patina-macros`, `patina-runtime`,
`patina-ir`, `patina-pipeline`, `patina-interpreter` and `patina-compat`, with
`patina-trace-derive`, whose output has none either. None of them had any.
`patina-repl`'s library forbids it too. Its binary denies it, allowing one by
one its two `std::env::set_var` calls: they are unsafe since edition 2024, and
sound because argument parsing runs before any thread starts. Its
pseudo-terminal test allows the one call into libc. Once stage 3 brands values
(`Value<'gc>`), turning a raw word into one is a `pub unsafe fn`, so a crate
that cannot write `unsafe` cannot do it.

These checks detect violations on today's collector. Stage 3 brought the
collect capability and `NoGcScope` (#702): a nested entry has no driver, so it
cannot reach a collection, and the depth backs that at run time. Stage 4e.5
deleted the weak continuation tables (#945), and with them the two windows
over the weak stores; the capture's and the invoke's windows stay, over the
extents' vectors and the object held in Rust (`PRD/GC_PRD.md`).

---

## 8. Why Cycles Are Fully Reclaimed Without GC-Managing Environments

The worry: closures create heap ↔ environment cycles
(`env binding → TaggedValue → Closure slot → HostPayload::Closure →
Rc<Environment> → …`), `Rc`
can't collect cycles, and the collector doesn't manage environments — so do
env cycles leak?

No, because the two edge directions have asymmetric ownership:

- **env → heap** edges are bare indices (`TaggedValue` in binding maps) — no
  ownership, invisible to `Rc`.
- **heap → env** edges are owning `Rc<Environment>` held **inside heap slots**
  or in host payloads the slot names (a tree-walker closure's captured env,
  `CpsContinuation.env`, an environment specifier's environment, #992, and
  a `Macro`'s `CompiledMacro.definition_env` and `foreign_expansions`
  environments, #1026). A VM closure's cycle runs through
  its unit's link table, outside the heap (below).

Every environment cycle must route through a heap slot, because binding maps
hold `TaggedValue`s, never `Rc<Environment>` directly, and parent chains are
acyclic trees. When a closure cluster becomes unreachable from roots:

1. the marker never marks the closure, continuation, specifier or macro;
2. the object holds only a `HostId`, and its payload (a
   capture's `Rc<CpsContinuation>`, a closure's shape and frame, a
   specifier's environment, a macro's body and relinks), the environment
   with it, is queued at classification and drops in the drain after the
   collection, before Scheme resumes, with no heap borrow held (§4.6, #987,
   #990, #992, #1026), so the cycle is broken in the same collection;
3. the environment's refcount falls; if that was the last strong ref, the env
   drops, dropping its binding maps (which held only non-owning indices);
4. anything those bindings pointed at was likewise unmarked and swept in the
   same collection (reachability is transitive).

`heap::trace_sentinels::a_foreign_expansion_environment_dies_with_its_macro`
pins steps 1–3 for a macro's `foreign_expansions` environment: it lives
past the sweep and dies in the drain (`finalize_queued`, #1026).

The same argument covers `set-cdr!` pair cycles trivially: an object of the
blocks owns nothing.

**Consequence:** the drain is load-bearing, not cosmetic. Deferring a
payload's drop past its collection would keep env cycles alive indefinitely
on a quiet heap.

**One edge outside the heap: a VM unit's namespace (#836).** A unit's link
table holds the namespace it was linked in by `Rc` (`LinkTable.namespace`),
and each of the unit's descriptors holds the table, which no body holds
since 4e.6 (#946). The code store never traces it: the
table, and the namespace with it, is traced only from a marked descriptor
(§5.2, #943). So the cycle a procedure makes, its namespace's slot → the
procedure → its descriptor → its unit's table → the namespace, has no root
in it once nothing reaches the procedure: the collection marks none of it,
the sweep frees the procedure and the descriptor, putting the table on the
code store's pending list, and the code-release hook, after the collection,
lets the unit go and drops the table, and with it the namespace's last
`Rc`. A namespace whose last holder was a unit therefore drops at code
release, not in the sweep, after the sweep has set L from the external
bytes it read: in the hook after a collection (`absorb_dead_code`), or in
`release_unit_if_unescaped` when the form or `eval` that ran a unit that
never escaped returns, which lets a specifier's namespace whose `eval` made
no closure go there, between collections. That is the usual end of a namespace
`environment` made with a procedure compiled in it, and of a redefined
library's: no closure holds it since #836, and the sweep that frees the
closures leaves the unit's table to hold it until the release. So the
collection's finish, which follows the release, settles L from the external
bytes held then, and arms the threshold from the settled L (§6.2): L, the
threshold and the collection's record count no namespace the release
dropped. A namespace a dead specifier and a released unit both hold is
given back once, by whichever drops the last `Rc`; if the unit was
released first, the specifier's classification gives its charge up (#992,
§4.6). What roots a namespace is, then: the
machine's `globals` for the program's; its registry entry for a library's,
from its load on (#677); its `OwnedEnvironment` for a host namespace; the
specifier object whose host payload holds it, for a specifier's; and for the namespace of code something can still
run, that code's unit. Only the code of a unit whose descriptor something
marks reads through its table, and the descriptor traces the table, which is
what lets a collection keep a placeholder only while such a holder lives.

**A replaced library's namespace (#614, #838).** `define-library` of a
name already loaded replaces the registry's entry
(`LibraryRegistry::register_or_replace`, the one replacement path), which
drops the old `Library`, its namespace's `Rc` and its export cells, and the
program's `import` re-points its import records to the new cells. What is
left of the old library is a cycle only the collector reaches: on the VM,
a slot's record → its cell → a closure → its descriptor → its unit's link
table → the namespace (above); on the tree-walker, a slot's record → its
cell → a closure → its environment; for a macro, a slot's record → its
cell → the `Macro` → its host payload → `CompiledMacro.definition_env`.
The collection finds the closures and macros dead, the drain drops the
macros' and the tree-walker closures' payloads (#1026), and on the VM the code release then lets
the unit go with the namespace's last `Rc`. #838's audit holds every
holder of a replaced namespace to SD3's two criteria, one for the
namespace and one for its records and cells. A namespace may be kept only
by a value or code taken from the old library: a closure, a continuation
whose frames run its code, a live macro object, a unit something can
still run, a live generated macro's `foreign_expansions` (§3.3; counted
by the owner's ruling of 2026-11-16 on #837's first PR, over an edge that
keeps only binding locations), and through their records over values that reach
its code, a kept environment specifier's namespace or an importing library
not yet redefined; a host's `Owned` handle on such a value is one too,
which the audit allows and no test of a replaced library pins. A record or
a cell keeps a namespace only through the value in its cell, when that
value reaches the old library's code (a procedure, a macro, a
continuation, or a structure, promise or parameter that holds one): a
cell's owner word is the fixnum `env_id << 4`, which names no namespace,
so a record and a cell over plain data keep nothing but themselves (§3.3,
§4.7). A live generated macro's **carried relinks** are holders of the same
kind (`MacroPayload.relinks`, #837's second PR, in the macro's host
payload since #1026): each is the
record of a binding of the old library's, and keeps the namespace where
the record's value reaches its code. For an identifier in the macro's
template that adds nothing to what `foreign_expansions` already holds; for
one that is only a pattern literal it is the only edge, since such a macro
inherits no identifier and keeps no environment of its generator's
expansion (the audit's `generated-macro-private` and
`generated-macro-literal` rows).

**A relinked identifier keeps nothing once its form is done.** Its record
is rooted by the pool of the form that expanded it, for the pool's life:
until `load_unit` has the unit on the VM, before the form runs, and until
the form's run returns on the tree-walker (§9.7). After that a relinked
*variable* reference is held by the code that expanded it, through its
link, for as long as that code lives (the `relink-variable` row: one
namespace above the baseline while the procedure is held, none once it is
dropped), and a relinked *keyword* reference by nothing at all: the
keyword was expanded, and the code names nothing of it (`relink-keyword`:
none at either reading). A keyword an expansion *defines* is a definition,
which lives while something can name it (§9.10). So every
reading of a release is **between top-level forms**: a program that
expands, redefines and measures inside one form reads the pool's hold on
the tree-walker and not on the VM, and each test of a release keeps its
steps in forms of their own.

No shape #838's audit found keeps a replaced namespace past the program's
last use any more. It found four, and each closed on its own. A relinked
variable left an alias in the program's namespace that named the old one by
`Rc` and was never removed (R-A), and a relinked keyword an alias whose
record reached the macro the replaced library defined, and so its
`definition_env` (R-B; one whose relinked keyword the library imports kept
no namespace, but each redefinition left an alias entry, a spelling and a
record): relinking installs nothing since #837's second PR, and both are
released. A macro-introduced top-level definition whose code links one of
the old library's bindings whose value reaches its code, or a keyword an
expansion defines at top level under a relinked spelling, bound at its
scopes (`define_syntax_binding`), whose macro's `foreign_expansions` names
the environment of the library that generated it, kept that namespace, one a
redefinition (R-C: with the keyword's 277 binding records, measured
2026-11-20 on both backends across 600 redefinitions), until 5c.9 (#1055)
released a definition nothing reaches (§9.10). R-D, a library whose body
keeps code quoting one of its own procedures, is released on both backends
since #942: the procedure, its unit, the namespace, the closure of the
quoting unit in the namespace's slot and that unit are a cycle that no root
reaches once the library is replaced, now that a unit's constants are its
descriptors' (§5.2). Until #942 the VM's code store traced every loaded
unit's constants in every collection, which rooted the cycle and kept it for
good (#866, whose fix the owner's ruling (a) of 2026-11-16 on #838's
question 2 left with stage 4e). The tests that hold it: `gc_shared_tests!`'s
`a_redefined_library_is_released`
(#614's program 1, its macro variant, the three relinking variants, a
private variable, a private keyword and an imported keyword, and R-C's two
shapes since 5c.9, every count flat across 600 redefinitions, `symbols`
among them),
`a_value_from_a_replaced_library_still_runs`, its twin for a relinked
private procedure, `a_relinked_procedure_from_a_replaced_library_still_runs`,
and `a_replaced_library_lives_only_as_long_as_its_holders` (the audit's
rows: the generated macros', a macro's `definition_env` alone, the
relinked variable's and keyword's, and R-C's among them);
`a_generated_macros_literal_survives_its_librarys_redefinition` and
`a_generated_macro_keeps_a_splices_keyword_across_its_librarys_redefinition`,
the two shapes where a carried relink is the only holder of the record it
names; R-D's pins, `gc_vm`'s
`a_library_body_s_code_quoting_its_own_procedure_lets_it_go` and
`gc_tree_walker`'s `a_library_body_s_code_quoting_its_own_procedure_is_released`;
`gc_namespace_bytes.rs`'s `a_replaced_library_with_a_procedure_is_released`;
`finished_forms_release_code.rs`'
`a_redefined_library_s_recursive_procedures_let_their_units_go`; and
`macro_definition_env.rs`'s
`an_early_link_keeps_the_old_library_binding_across_a_redefinition`,
`a_relinked_link_keeps_the_old_library_binding_across_a_redefinition`,
`a_relinked_keyword_keeps_no_definition_namespace` and
`a_relinked_imported_keyword_leaves_nothing_of_the_replaced_library`.

**At the end of a heap's life.** Until #704 an environment held the heap it
allocates in (`Environment.heap`, a `SharedHeap`), so every heap → env edge
above also closed a loop through the heap's own `Rc`, and once the
interpreter was dropped nothing would collect again: the heap stayed alive
with everything in it, an unclosed file port's unwritten output among it
(#604). An environment now carries only its heap's number
(`Environment::heap_id`, which `Heap::assert_own` checks), so no loop runs
through the heap, and it is freed with its owner's last handle. Each heap's
owner, the VM backend or the tree-walker's `Evaluator`, still tears the
heap down from its `Drop` (`patina_core::heap::teardown`). Under the heap's
borrow, a sweep with nothing marked judges every object dead, so every
environment payload is queued, and every port object's entry but a file port's
leaves the `PortTable`; then, with the borrow released, the drain finalizes
every `FinalRegistry` entry, live or queued, so each file port whose last
`Rc` its entry held flushes and closes with no heap borrow open (§4.6, #785,
F5). A heap someone still holds a borrow of, or a `NoGcScope` over, is left
as it is. Under the borrow, teardown first puts the interpreter's standard ports back as its
current ports (`Instance::reset_current_ports`, #618), so a file port left
current drops and is written out with the rest. The
interned symbols and core forms go with their slots. Values do not outlive
their interpreter: one kept past it names a freed slot, which a check build
refuses as a use after free (§4.5). The hosts' handles go with their table,
which teardown drops: a handle kept past its interpreter holds a dead
reference, which the heap refuses to read, and dropping it does nothing
(#605). The `PortTable` and the `FinalRegistry` do not: the table teardown
starts takes them over, empty once the drain has run, so the heap keeps one
of each for its life (#785). Nor does the `PlaceholderList` (#836): carried
over, it lets the teardown sweep's pass, which finds nothing marked, empty
the placeholder store of every namespace that outlives the heap, its bits
judging every pair dead (5b.5). The environments the
table holds go with it; until #704 each held
the heap and closed the same cycle (#620), and
`a_held_environment_does_not_keep_its_heap_alive` now pins that none does.
`heap_teardown.rs` holds both backends to it, and
`teardown_forgets_every_object_and_frees_the_heap` the sweep's part. It
also holds them to the carrier's teardown (§6): a thread posts to each
interpreter's interrupt handle while the interpreter is dropped, and a post
begun after the drop reaches nothing (#701).

The heap's `cond-expand` library-availability service is metadata outside the
Scheme arenas. Its runtime implementation holds **weak** references to the
library and loader registries, never library environments or `TaggedValue`s.
It therefore adds no GC roots and cannot form a strong heap → registry → heap
cycle. `availability_handles_do_not_retain_registries` pins that ownership boundary;
the backends remain the registry owners.

---

## 9. Known Hazards and Policies

### 9.1 Syntax provenance

Program parsers allocate a distinct, empty-scoped `Identifier` for each written
identifier. Its `written` flag preserves ordinary symbol semantics in macro
scope edits, template compilation and ellipsis recognition; an expansion's
identifiers remain distinct from these annotated source names. Ordinary datum
parsers and Scheme `read` still intern symbols and allocate no source metadata.
An identifier holds its location (#791, GC stage 4c.5): the id of an
entry in the heap's document tables (`heap/documents.rs`), behind a
`HeapTable` as the scope-set table is (5e.2, #1057). An entry holds the identifier's own span, its expansion chain, and
for an identifier at the head of a list the list's span, its form span
(decision 16: both spans are kept), each span in a slot that holds its
document and source name. Entries are interned by their spans and their
chain's newest link (decision 14: chains are not interned), so the
identifiers one expansion gives one location share an entry. A copy takes
its original's id with no write. The reader gives a head its form span when
the list closes, in the same entry as its own span; an identifier that heads
two lists through a datum label has none. An expansion's stamp is made in
the expander's output flip (#794, `Cx::rescope_identifiers_stamped`): the
flip copies each identifier of the expansion, a name the reader wrote too,
with its set and `written` flag kept, and allocates each copy with its
stamped source id, its own location or the use's where it has none, with
the chain extended under #612's rule (`ExpansionChain::extendable`), one
new link for each distinct prefix. So an expansion is walked once, a source
id is final when its identifier is made, and an entry made since the last
collection is carried only by identifiers made since then, as a minor
collection that prunes young entries alone requires from stage 7; inside a
nested macro definition the copy keeps the outer chain (`wrap → bad`).
Chains stay shared links with a form number, interned neither per document
nor per heap (decision 14): at `86baed1b` a libload ended with about 13,000
live links of 64 B, 0.8 MiB, which is all interning could save (#794's
issue). A template's literal is held as a re-sourced copy
whose chain is the template's. A list is located by its head (#792, DESIGN
E.1): its location is the form span of the identifier it starts with.
The reader records identifiers only, and a quote abbreviation's head is a
written identifier, located at the prefix with the abbreviation as its form
span. The head of each list a template builds takes the macro's use as its
form span (decision 16), or none where the use has none, so the list reports
the use while a reference the template introduces reports the template's
text; the stamp writes identifier entries only. A list whose head is no
identifier, a vector, a string and every other datum has no location: lost,
never misattributed. Quoted data given to `eval` has none either, since
quote stripping turns its identifiers into symbols (decision 11). The table
keyed by raw bits that located lists, vectors and strings until then went with
#793, its prune and `TaggedValue::from_raw` with it, and syntax is `Drop`-free:
an identifier's payload is words and ids. Desugaring
reads locations through the identifiers, never an interned symbol as an
occurrence key. On the VM a call whose expression has no location records
the nearest enclosing expression's in its procedure, or an entry of no
location where the procedure's code map has one already
(`docs/VM_ISA.md`), so it takes no location from an expression before it. Scope edits preserve
provenance; stripping syntax identifiers into quoted data preserves graph
sharing and cycles, using the same iterative graph copier. A memo shared by all
quotes in one form preserves sharing across separate insertions of a macro
argument; it lives in the form's context (`FormCx`) and is dropped with it, so
it outlives no form and sees no collection (#704).

**An identifier carries its spelling's symbol** (#790). Since GC stage 4c.4
`Identifier.name` is a symbol's word, not an `Rc<str>` of its own. The reader
interns each spelling it reads (`Parser::identifier`: one lookup per
occurrence, one symbol per distinct spelling) and makes each occurrence's
identifier for that symbol (`alloc_source_identifier_for`). A copy takes the
symbol it already has, with no lookup: the scope-edit walks
(`Cx::rescope_identifiers`, and `rescope_identifiers_stamped`, the
expander's output flip since #794), the expander's mark of a substituted identifier,
and its mark of a substituted symbol, whose identifier carries that symbol. A
template's `Template::Symbol` names its symbol among the macro object's
literals by `LiteralId` (#718), interned once when the template is compiled,
so each use reads it there; the escaped ellipsis a template compiles interns.
Quote stripping and the quasiquote derivation answer the identifier's symbol
(`Cx::identifier_datum`, `Cx::strip_identifiers_memo`), and `eqv?` compares
the words. `alloc_identifier` and `alloc_source_identifier` still take a
spelling and intern it, the accessors answer the spelling, read through the
symbol, and the holders off the heap keep `Rc<str>` names (`CoreExpr`,
`CpsExpr`, `Environment`, `CompiledMacro`, `IdentifierKey`).

**A relinked spelling is the one name no table interns.** `rewrite_refs` gives
a relinked identifier a spelling that is bound nowhere (#837), and interning
it would keep a symbol for good for each redefinition of a library whose macro
relinks (`a_redefined_library_is_released`'s `relinkv`, `relinkk` and
`relinkki` hold `symbols` flat). So its name is a symbol object the intern
table does not hold, made once for each spelling a relinking gives
(`Cx::relinked_name`, an opaque `RelinkedName`, so that no such symbol becomes
a datum) and flagged on the identifier (`relinked`), which the copies carry.
Only the identifiers that carry it keep it, by their trace, and the sweep
frees it with them; `symbols` never counts it. `eqv?` compares the spellings
where either name is relinked, so two relinked identifiers of one spelling,
and one and the interned symbol of its spelling, stay `eqv?`, as every
identifier of one spelling was. In quoted data a relinked identifier is the
name its template wrote, which the desugarer's table of the form answers
(#887; `docs/MACRO_SYSTEM.md`): `identifier_datum` answers the rest, and a
debug build panics on a relinked one asked of it. Until then it interned the
spelling, a symbol for each redefinition of a library whose template hands a
private name to a macro that quotes it. The identifier allocators
assert in debug builds that a name is an interned symbol of its heap, and
that a relinked one's is a symbol the table does not hold.

The document tables are not **a root**. Marking an identifier sets its entry's bit in the
collection's mark bits; the sweep frees every entry whose bit is clear,
drops a slot left with no entry, and numbers the entries kept again from 1,
in their order; the heap gives each live identifier its entry's new id in the
same sweep, in a pass over the blocks' start bytes that only a sweep which
moved an entry makes. No id is kept outside an identifier, and check builds panic on
the read of an id past the compacted table. The document tables charge their
buffers as external bytes (§6), and `(gc-stats)`'s `documents` reads their
slots. Compaction of a streaming document is another matter, and frees no
entry (decision 17): only the marks do, so
an old location keeps its line and column and loses its excerpt. There is
no drain shared between nested loaders,
and a later parse cannot see stale provenance. Spans retain an `Arc` to a source
document containing text and a line-start index, but no Scheme values. Expansion
chains travel with each expanded span, so separate uses of a template do not
accumulate history at its definition. A chain is a list of shared links
(`ExpansionChain`): extending one is one allocation, and the nodes of an
expansion with the same history share the new link; copying every name for
every node made large library imports consume gigabytes while collection is
deferred. Each link records the top-level form whose expansion made it, and an
expansion extends only a chain its own form made: a datum that `eval` expands
again keeps the chains an earlier expansion left on the pairs a macro splices
into its output, as `case` does its clauses, and extending those grew memory and
time with every `eval` (#612). The exception is a chain a macro's template holds,
on a symbol written in it or on an identifier an outer expansion introduced into
it: each use introduces a copy and extends that, so a macro another macro's
expansion defined reports `def-bad → bad` from any later form, and the
template's own copy never accumulates.
A copy of an identifier shares its original's entry, which `record_source`
replaces only when that occurrence's provenance changes. The entries own no
Scheme values. IR, bytecode and errors retain a document
independently of the parsed syntax's lifetime. `SourceLocation` remains `Send + Sync`.

`SourceMap` holds the primary document used by streaming input and parse error
formatting. It used to keep a snapshot of parsed node locations as well, keyed by
raw bits and pruned between top-level forms from a capped buffer of the slots
sweep freed; the reader also recorded the span of every element of a list or
vector, immediates included. Nothing outside tests read either, and both went
with the freed-slot buffer, as did the throwaway `SourceMap` a library body's
desugarer made for each expansion (#643); what was left of the table's API, as
no-ops, went at 5e (#1057). Streaming documents forget old lines under the
existing text budget, preserving the unfinished datum; old compiled locations
still report their file/line/column but cannot quote text that was deliberately
discarded.

### 9.2 Symbol table

The heap's intern table (`InternTable` in `heap/symbols.rs`, 5c.6, #1055) is
weak (SD2, and ruling 8 on #782): it finds a name's one symbol while
something holds it, and keeps none alive. No marking takes it for a root. A
major finds the symbols its marking left dead at step 6 of its epilogue
(`CoreSteps::prune_tables`), and drops their entries before it gives the heap
back (`InternTable::remove`), by keyed hash and word, reading no name, since
their granules are free by then; a table a burst of names left at most an
eighth full is made again smaller. A name interned after that makes a new
symbol. Until 5c.6 the table was a root set, and interned symbols immortal.

A program cannot tell. Four rules hold that:

- **Whatever holds a symbol is traced**, or holds it for no longer than a
  call beneath which nothing collects: ruling 8's inventory of the Rust
  structures that keep names (on #1055) found every one keyed by a Rust
  string or traced. A symbol handed across a boundary no trace covers is held
  by a handle (`Owned`) or pinned, which `AGENTS.md` states as a rule.
- **An interned symbol as an ephemeron's key is strong**
  (`block_ephemerons::holds_key`, by the key's header, which the marker asks
  through `ObjectModel::holds_key`): the
  program can make the key again from its name,
  and would find the pair broken, so an ephemeron keyed by one holds it and
  its datum as fields, as a weak table's entry does (`(srfi 125)`'s are
  ephemerons), and never breaks for it. One keyed by a symbol no table holds
  breaks as any other.
- **A symbol's hash is its name's** (`symbol_name_hash`), so a symbol made
  again lands where the dropped one did in a table keyed by identity.
- **A name's prune is before any lookup**: nothing interns between the
  marking and the end of the major, where the table is whole again.

`gc_shared_tests!`'s `a_name_interned_again_is_the_symbol_still_held` holds
the first two for sixteen kinds of holder, on both backends and under zeal,
and `a_name_nothing_holds_is_dropped_and_hashes_the_same_again` the third
beside the prune itself; core's are in `heap/symbols.rs`. The steady lane's
`sym-churn` and `unbound-ref` rows hold the count of symbols flat (SS1 and
SS5 of `PRD/GC_PRD.md` §17.4).

It is open addressing over a power of two of 16-byte slots, each a symbol's
word and its name's *keyed* hash: std's SipHash under a key drawn for the
heap, which a program cannot aim collisions at (ruling 8 (4) on #782), where
the hash a symbol holds is fixed. A lookup compares the keyed hash, then the
name in the symbol; a growth moves slots and reads no name, and a removal
moves the entries of its probe up, leaving no tombstone. Until 5c.6 it was a `HashMap<String, TaggedValue>`, which held every name twice.

Since #790 the reader interns every spelling of a program's text (§9.1). From
then until 5c.6 each stayed for the heap's life; now it goes with the
identifiers and the code that name it, so a REPL or stdin session no longer
keeps every name it was typed. Measured at #790 (2026-11-21), after libload's 25 imports
and `(patina debug)` `symbols` read 4,304 on both backends, where it read
620. A relinked identifier's
name is not in the table (§9.1). An identifier's trace (§4.3) is what keeps
its name's symbol alive.

### 9.3 Transient raw-bits sets

Cycle-detection helpers (the heap's list walks, the parser's and the datum
writer's) key transient `HashSet`s by `tv.raw()`.
These are within-call only; safe because GC never runs mid-traversal
(deferral / no safe point inside them).

### 9.4 `Rc`-shared structures need dedup or tracing goes exponential

Any persistent structure whose nodes capture the tail below them must be
memoized by pointer identity, or a single trace is exponential rather than
linear. The tree-walker's `ContEnv` is exactly this shape — every
`ContValue::Local` captures the chain below it, so node *k* holds a chain of
length *k−1* and an un-memoized walk costs `2ⁿ − 1` node visits. Measured
before the fix: **6.8 s for one collection at nesting depth 26**, roughly
1.9× per added level.

This is why every `Rc`-shared structure the collector walks has a dedup set,
in the visitor's walk state (`TreeWalks`, `heap/walks.rs`, D1 (b) on
#1053): environments', continuations', code's and `ContEnv` chains', and why
a root provider hands such a structure to core's walks whole (`walks::env`,
`continuation`, `cont_env`, `expr_literals`, functions, not methods of the
trait; a provider reaches them through its derived trace's leaves) rather
than walking it: the walks walk it once however many paths reach it. **On the VM:** `VmContinuation`
snapshots and `CodeObject` sharing have the same potential: every frame of a
deep recursion names the same descriptor, which the marker marks once, and
a unit's members share one link table, which the marker traces once a
collection, passing over a repeat of the last table it traced before it
asks its set of link tables (`CorePayloads::trace` since 5c.3, #943).
Until 4e.3 a frame handed its code over by id, through a method of its own,
`SlotVisitor::code` (#836). The tree-walker's walks are kept:
its frames remain `Rc<Environment>` (`PRD/GC_PRD.md` §11.4), and 4f's host
payloads go on holding frames, continuation environments and code, so the
final contract keeps a deduplicated walk of `env`, `cont_env` and
`expr_literals` (`PRD/GC_PRD.md` §14). They were declared on core's
`SlotVisitor` until 5a (4f.8, #993), and since 5a.3 are core's functions
over the walk state every visitor answers (`SlotVisitor::walks`), so that
`patina-gc`'s trait names no core type: its walk state is the model's
`M::Walks` (`TreeWalks` for `CoreModel`), and its drain the walk state's
`WalkState::drain`, which the marker runs through `CoreModel::drain_walks`
(5a.3's PR 4b). `continuation` stays with them: the tree-walker's parked
escape holds a continuation's `Rc` bare, and a continuation value's `Jump`
or `ComposableInvokeStep` holds one as its `target` (a full jump's, or an
abort's or exit's landing) wherever that value lives — on the trampoline,
or inside another capture's continuation when one is captured mid-jump, so
a payload's trace reaches the walk too. (`ContValue::Captured` holds one,
but nothing constructs it.) A host payload is reported by its id,
`host(id)`, declared on the trait since 5a.3: only the owner's arm in the
marker's object trace reports one, and `trace_host` (`heap/gc.rs`) clones
the payload's `Rc`s out of the table and traces them, inside the one
fixpoint (§4.6). A major hands its ids to `CorePayloads::trace`
(`heap/major.rs`), and both end in `trace_payload`; what that trace meets, a nested continuation among it, goes through
the walks above.

**Dedup does not bound the Rust call stack.** Larceny family 6 exposed this
on 2026-09-12: `trace_cont_value(Local)` called `trace_cont_env`, which called
`trace_cont_value` for the next local continuation. Each node was visited
only once, but a deep chain still overflowed during collection. The existing
iterative walk through boxed wrappers did not cover this edge.
The continuation-environment walk (`trace_cont_env` then,
`walks::cont_env` since 5a.3) now
deduplicates on enqueue and queues an O(1) `ContEnv` snapshot.
The marker's drain processes these through `CoreModel::drain_walks`, the
model's walk state's drain (`WalkState::drain`, which `TreeWalks`'
delegates to `walks::drain`), alongside heap
values, captured continuations and environments, until the heap's worklist
and the walk state's three queues are empty. The snapshot
keeps queued entries alive, and every local continuation still traces its
environment, expression literals and captured continuation environment.
`collection_at_deep_call_depth_preserves_suspended_values` in
`crates/patina-tests/tests/gc_tree_walker.rs` collects with 50,000 suspended
calls and then reads the distinct heap pair retained by each call; the
depth-30 timing guard beside it continues to check shared-tail dedup.

### 9.5 Root sets that grow without bound (measured)

Two roots scaled with *everything ever created* rather than with live data, so
the pause grew monotonically in a long-running process. They were recorded
here because they are invisible until a session runs long; the first no longer
does.

**`code_store` constants.** Code objects were never evicted, so every compiled
top-level form added roots permanently. Since #338 a form's code is released,
constants and all, once no frame, captured continuation or live closure can run
it, and the store follows the code still in use; since #942 and #943 a unit's
constants are its code descriptors', traced only while one is marked, and the
store roots nothing, so a collection walks no table of loaded code (§5.2,
"Code descriptors"). What follows is the measurement from before #338; a
program that keeps a great many closures alive marks their descriptors'
constants as ordinary edges. Instrumented over one 130 ms chibi run
(17 collections), `code_store` grew **356 → 4,660 code objects** and the scan
grew **8.8 µs → 107–151 µs per collection** — by the last collection, **57% of
the entire root-tracing phase** and ~19% of the pause. The cost is the hash-map
walk and chasing scattered `Rc<CodeObject>`s, not the marking (only ~1.9
constants each). Fix: append constants to one flat `Vec<TaggedValue>` at load
time and report it once, or mark them into a persistent immortal bitmap
seeded into `MarkBits::for_heap`. The same argument applied to the symbol
table, which marking began with at every collection until 5c.6 made
it weak (§9.2).

**Continuation side tables — FIXED (2026-08-05, #19); deleted (4e.5, #945).**
Since 4e.5 a continuation is a heap object whose payload is words, traced as
an edge by the marker from whatever holds it and freed by the sweep when
nothing does (§4.3, §5.2): there is no table to grow and no weak kind left
but ephemerons. What follows is the record of the tables, and of the weak-id
protocol that held them from #19 to 4e.5. Nothing ever
removed entries from `continuation_store` / `delimited_continuation_store`.
With 20 000 `call/cc` captures whose continuations are immediately discarded,
a collection spent **1 456 µs of a 1.79 ms pause (81%) in root tracing** — and
every register and frame snapshot those dead continuations pinned stayed
unreclaimable. Worse than the pause: snapshots routinely contain *other*
continuation refs, so the strong tables pinned themselves transitively —
`ctak` grew to 4 GB RSS and died thrashing.

The same fixpoint also drove SRFI 124 ephemerons, then the second weak-key
kind in the heap, and drives them alone since 4e.5. They shared one loop
rather than running in sequence: retaining an ephemeron could mark a
`VmContinuationRef`, and tracing a weak payload could reach an ephemeron, so
either order left one kind discovering work after the other had stopped
(`ephemerons.rs`' `an_ephemeron_holding_a_continuation_keeps_its_payload`
holds the object to it still). Termination was unchanged in character — an id
entered the queue at most once, and each retaining round permanently removes
a pair from a finite pending set. Since 5a.12b (#609) there are no rounds:
a pair whose key is unmarked waits on the key's word in a pending map, and
the mark of the key wakes it inside the same drain, so each pair is checked
once.

The VM's code ids were a third kind in the same loop from #836 to 4e.3: a
marked closure, a frame's code and the running code reported the id of the
code they ran, and a round of the loop broadcast the new ones to
`RootProvider::trace_code_ids`, which traced each unit's link table. Since
#943 a unit's descriptors hold its table and the marker traces it from them
as it drains, so the table needs no round: what it reaches is marked in the
drain that marked the descriptor, wherever in the fixpoint that came.

From #19 to 4e.5 the stores were weak tables keyed by their ref objects, resolved as an
ephemeron-style fixpoint: `trace_roots` skipped the stores; marking recorded the
id of every `VmContinuationRef` / `VmDelimitedContinuationRef` it reached;
`run_mark_phase` then alternated `RootProvider::trace_weak_ids` broadcasts (the VM traced
payloads for newly recorded ids — which could mark further refs) with worklist
drains until quiescent, and `RootProvider::sweep_weak` pruned entries whose id was
never recorded. A whole dead chain went in one collection because dead
payloads were never traced at all. Continuation ids were minted by the `Heap`
from one counter shared by both continuation kinds and every `VmState` on the
heap, so an id named at most one side-table entry ever — which is what made
the single shared id namespace and the broadcast to every provider sound.
Soundness otherwise rested on the safe-point discipline: capture and
invocation each touched a store only within one instruction dispatch, and
nested loops deferred, so at a collecting safe point an unmarked ref proved its
payload unreachable (this is the `is_outermost` care the plan called for); two
`AssertNoGc` windows held the handle's allocation and the store's entry
together. Measured after: `ctak` ran CPU-bound at flat ~220 MB RSS, and 20 000
dead captures left single-digit net live objects. The object keeps both
properties with no protocol: a dead chain is unmarked, and so freed in one
sweep (`continuation_object_tests.rs`), and the deferral of nested loops no
longer carries a table's soundness, which is what let 4e.8b open the loops a
load stub's instruction starts (Q3 on #782, #948).

### 9.6 Macro literals

A macro object holds the literals of its patterns and templates
(a vector of its own, `heap/block_macros.rs`) and traces them as any value
field; a pattern or template names one by index (`LiteralId`), and the
matcher and expander read it through the macro's value
(`Heap::macro_literal`, `Cx::macro_literal`, #718). Until then the
patterns and templates held the literals as words, and the compiled macro
held a `SharedHeap` clone for them. Now no `CompiledMacro` holds a word or a
heap, so one held anywhere, cloned or outliving its object, names nothing a
collection can free, and a context can read a literal as a `Value` without
the raw-word API.

A macro carries a second vector for the same reason (#837):
`relinks: Box<[CarriedRelink]>`, the relinked identifiers among its
literals, each the identifier's key (its spelling in the macro, the scope of
the expansion that relinked it, the spelling its generator's template wrote)
with the binding record it was relinked to. Key and record are one
structure, so there are no two halves to keep in step and a
`CompiledMacro` gains no field. The object held the vector until 4g.8
moved it, with the body, into the macro's host payload
(`MacroPayload { body, relinks }`, #1026, §4.6); the object keeps
their count, in its header, so that the byte account still charges them as its
own and a macro that carries none answers none without reading the table
(`Heap::macro_relinks`, which clones them out). The record is the one word;
the object's trace reaches it through the payload's and `CarriedRelink`'s
derived traces, and it lives exactly as long as the macro, until the drain
drops the dead macro's payload. A context writes them with
`Cx::alloc_macro_with_relinks` and reads them back branded with
`Cx::macro_relinks`; `alloc_macro` makes an object with none, and an empty
vector allocates nothing. The context's is the one way in from outside
core: `Heap`'s allocator for one is core's own, since a `CarriedRelink` is
an unbranded record. A check build refuses a carried record that is a
placeholder, a read-through record or the by-name record
(`Record::refused_as_a_link`), as `LinkTable::link_in` refuses a pinned
one, and a `Carried` whose handle early binding branded. The byte account charges a relink its 48 bytes, `carried` of them since
#1026. The desugarer
makes one for each relinked identifier among the literals of a macro it
compiles (`Desugarer::relinks_carried_by`), and one for each earlier
relinking of such an identifier (#887), which only a generated macro
has, and puts each back in the table of a form that expands the macro,
pooled there, before the expansion (`put_back_carried`), since #837's
second PR.

### 9.7 The `CoreExpr` literal pool

A form's `CoreExpr` holds no heap word (#705; `PRD/GC_PRD.md` §11.3, M2).
Each literal is a `Lit` (`crates/patina-core/src/literal_pool.rs`):
- **An immediate** is held inline.
- **Anything on the heap** is an entry of the `LiteralPool` of the
  compilation that made it: a `Literal`'s value, a `Quote`'s datum, a
  quasiquote template's data, an `Import`'s sets, and the quasiquote
  constructors a backend adds.
- **Rooting.** The pool is registered with the heap's root set for its life,
  and reports each entry as a slot, which a collector that moves can update
  in place.
- **Reading.** A safe crate reads an entry as a value through the pool
  (`LiteralPool::value`), with no raw-word API. A backend copies its word
  into the code it runs: the VM in pass 2, the tree-walker in the CPS
  transform.
- **Scoped to one compilation.** Each backend makes a pool for each form it
  compiles, in `eval`'s expansion and a library's body forms as well as at
  the top level. It keeps the pool until the code that holds the literals is
  traced in its own right (#869): the VM's constants once `load_unit`, which
  takes the pool, has put them in the unit's descriptors, under the unit's
  window, so the pool goes before the form runs; the tree-walker's `CpsExpr` once the run that roots
  it, which takes the pool, has returned; and a `Step::Eval`'s tree at the
  next retirement, the start of the driver's next collection, before it
  marks, or a run's return, each after its trampoline has taken it as a step
  (§7's rooted windows). So a pool never holds more than one form's quoted
  text, and nothing it held stays live through it once its form is done:
  `an_evald_datum_is_let_go_of_by_the_next_collection` and
  `an_evald_datum_is_let_go_of_by_the_next_safe_point_collection` hold an
  `eval`'d datum to that within its run.
- **Links** (#837). A `Var` or `Set` may carry a `Link`, a binding record
  an early-bound template reference is bound to: an entry of the same
  table, so the pool roots the record, its cell and the value as it roots a
  literal, from `Cx::early_link`, beneath the desugarer's context, which
  brands the handle (`Linkable<'gc>`, so a safe crate cannot pool one a
  collection has freed), to the code. It is made only by
  `LiteralPool::add_link` and read only by `LiteralPool::link`, which
  answers a `BindingLink` for a backend to copy into its code (the VM's
  pass 2, into a pinned entry of the unit's link table) and asserts the
  pool's id in every build; `LiteralPool::value` takes a `Lit`, so a record
  never reaches a program as a value. A `Link` also says what linked it
  (`LinkKind`, the top bit of its index, so a pool holds fewer than 2^31
  entries, literals and links together); `Cx::linkable` brands a pooled
  link again beneath a context. The desugarer makes one for each
  early-bound reference since 4b.10's switch, and one for each mention
  an expansion relinks since #837's second PR
  (`Desugarer::note_relinked`), whether or not the mention is ever
  emitted as a reference: a keyword's is read at desugar time and
  leaves the pool with the form, so it is live until the form is loaded
  (the VM) or has run (the tree-walker) and no longer, which is why a
  release is read between top-level forms (§8). The tree-walker's CPS transform copies
  an emitted reference's into the `CpsExpr`, which then holds the record
  itself (§4.4).
- **Tests.** `a_collection_keeps_a_pooled_literal` and
  `a_collection_keeps_a_pooled_links_record` are the sentinels, and
  `literal_pools.rs` holds every compilation path to dropping its pool.
- **Why indices, not a root beside the words.** Until the pool, the literals
  were words in the tree, sound only because nothing collects while a form is
  desugared and compiled. A pool rooting those same words would have kept
  that soundness, but not a collector that moves, which would leave the
  tree's copies stale, and not a safe crate's read, which would need the
  raw-word API.

**`Step` state takes the machine's route, not the pool.** A resumable
primitive's state lives across the call it suspends for, not within a
compilation. The machine roots it in the suspended frame (`resume_stub` on
the VM, the `ResumePrimitive` continuation on the tree-walker), and hands
it back on resume: as a value, once primitives take a context (#706).

---

### 9.8 The memory model, and who synchronizes (#711)

`PRD/GC_PRD.md` §18.2 states the memory model at stage 3, for a build with
more than one carrier, which no lane runs before stage 9:
- **No crash, no tearing and no uninitialized object.** A program that races
  on a Scheme object may read any value written to it, but never a mix of two
  writes, never an object before its initializing stores, and never a crash.
- **Every read returns some written value.**
- **Happens-before only through mutexes, condition variables, thread start
  and join.** Nothing else orders one thread's plain write for another.

**Who synchronizes** (rule 9):
- **State implemented in Rust synchronizes itself:** ports, tables,
  registries, promise forcing, the source map. In the default build it is
  plain, behind one wrapper (`HeapTable`, #687), which the threaded build
  puts its lock in: the intern table and the scope-set table too since
  5e.2 (#1057, §4.1).
- **Structures built in Scheme do not synchronize:** hashtables, records,
  vectors. Their users lock them, as in Chez.

**The `threaded` feature** (`patina-core`'s, which forwards to
`patina-gc`'s) compiles the accessor bodies such a build needs. Nothing
ships it before stage 9, enabling it needs decision 7, and
`--all-features` clippy lints it. `patina-gc`'s unit tests run under it too,
in the same CI job, since 5d.7 (#1056).
- **The `Mutator`'s own words** are atomics, read and written relaxed, at the
  offsets §14 fixes (`patina-gc`'s `cells`). The words other threads
  write were atomics already. The barrier mode is one too, since 5a.3's
  PR 5 (`U8`).
- **The funnel's word stores** land through `HeapSlot::store`, a relaxed
  atomic store there, so a reader never sees a torn word; `store_word`,
  which wrote the arenas' words so, went with the vector arena (5d.2). A
  record's field, a plain store while records were in the object arena,
  lands so too since 5d.5.
- **`HeapSlot::compare_exchange`** (5d.7, #1056; addition C5 of §18.6)
  writes a word where the slot holds the one expected, in one step, and
  answers the word it held either way. It is there for the updates that
  carriers of one heap will race to make; nothing calls it before stage 9.
  It is stronger than the slot's load and store: a release where it writes
  and an acquire where it reads, so that it publishes what the new word
  names (§18.2, rule 4). It runs no barrier, as `HeapSlot::store` runs none:
  the funnel owes one for what it wrote. In the default build it is a test
  and a plain store.
- **Every slot is reported where it lives**, as in the default build:
  root storage is `ValueSlot` since 5a.12a, whose `HeapSlot` is an atomic
  here. Until 5a.12a's PR 4 a `Cell<TaggedValue>` was reported by copy
  here, the plain build's cast of one to a slot (`HeapSlot::from_cell`)
  being absent, which made the feature the one in `patina-gc` that was
  not additive; with the cast gone, every item exists in both builds.
- **`HeapTable` is behind a `Mutex`.** A nested access, which the default
  build's `RefCell` panics on, waits on its own lock there, so the default
  build is where a nested one is found. The table is `patina-gc`'s since
  5a.3, so the lock is behind that crate's `threaded`, which core's
  forwards to.
- **The metadata byte** is `patina-gc`'s `MetaByte` (5a.5, #1053): a
  `Cell<u8>`, and in this build an `AtomicU8` read and written relaxed, as
  a `HeapSlot`'s word is, whose `set_state` is a compare-and-swap loop that
  keeps the other bits, so a mutator's `HASHED` is not lost.

**C9:** three checks keep state that more than one carrier could not share
from growing.
- **No new `thread_local!`**, by #622's clippy rule and its listed statics
  (§7).
- **No `static mut`** in any crate. Nothing is listed.
- **No `Rc`, `RefCell` or `Cell` in a heap object.** Rule 3 of §18.2 took
  them out by stage 5, and since 5e.1 (#1057) the compiler keeps them out:
  every kind is declared in `declare_layouts!`, which gives each field a role
  and takes a word that is not a value only as bits (`RawBits`), so a field
  that needs `Drop` or shares state does not compile. Until then two lists in
  `crates/patina-interpreter/src/reentry_lint_control.rs`, `SHARED_PAYLOADS`
  (#711) and `DROP_PAYLOADS` (#1027), named the object arena's payload fields
  that did, each with the stage that took it out, held to the source by a
  scan and to the compiler's `needs_drop`.

The second is a test in that file, with a synthetic declaration as its
positive control; beside it, `the_heap_holds_no_arena` refuses a `Vec` of
objects on `Heap`.

**C11:** the types every carrier shares are `Send + Sync`, asserted in one
test (`crates/patina-tests/tests/carrier_types.rs`): the `InterruptHandle`
(#701), the `PrimitiveRegistry` (#710) and the VM's `CodeBody` (#946, §5.2's
"Code descriptors").

### 9.9 The scope-set table (#788)

An identifier used to own its scope set, a sorted `SmallVec` of scope ids
that spilled past three, and each scope edit built a set for each identifier
it changed. Since GC stage 4c.2 (#788) it holds the id of its set's entry in
the heap's `ScopeSetTable` (`heap/scope_sets.rs`): `Identifier.scopes` is a
`ScopeSetId`, a `u32`, and equal sets share an entry, found by an index by
contents. Id 0 is the empty set, made with the table and never given up.
`Heap::alloc_identifier` interns the set it is given, and the reader's
allocators, `alloc_source_identifier` and `alloc_source_identifier_for`, take
id 0 with no lookup.

- **Ids stay in core.** `ScopeSetId` is opaque and in a private module, so no
  code outside `patina-core` can name one. The accessors stay set-valued:
  `Heap::get_identifier_data` lends the set from the table, the owned and
  `Cx` forms clone it, and `alloc_identifier` takes a `ScopeSet`. So every
  holder off the heap keeps owned sets, as decision 13 on #782 has it:
  `CoreExpr`, `CpsExpr` and its linked references (#872), `Environment`'s
  scoped bindings, `CompiledMacro`, the VM's `alpha_rename`, and #837's
  `EarlyBinding.relinked` (keyed by `ScopeId`), `RelinkedEmit.scopes` and
  `CarriedRelink.guard`, a `ScopeId` in a macro's host payload's
  `MacroPayload.relinks` (#1026).
- **A `ScopeId` is never reused; a set's id is.** Scopes are still minted by
  `ScopeId::fresh`, in increasing order, and #788 calls it nowhere:
  `ScopeSet::introducing_scope`, #613's scoped index and #837's relinked
  spellings all rest on that order.
- **Not a root, and no `Trace`.** The table holds sets of scope ids, which
  hold no value, as the document tables hold none (§9.1). Marking an identifier
  sets its id's bit in `MarkBits::scope_sets` (§4.2, §4.3), as marking a
  macro object sets its template scopes' (§9.10, #789), and the sweep frees
  every entry whose bit is clear (§4.5). So right after a collection the
  table holds exactly the sets the marked identifiers carry, a macro
  object's literals among them, and the live macro objects' template
  scopes, and between collections those and the ones interned since
  (decision 19 on #782). A set a macro's literal vector keeps
  outlives the form that made it (#788's `def-getter` shape), which is why
  the table is per heap rather than per form.
- **Walks intern once per distinct set.** `Cx::rescope_identifiers`, the
  expander's input flip and the desugarer's scope additions, and
  `rescope_identifiers_stamped`, its output flip (#794), each read every
  identifier in place, lend its set to `picks`, and run `rescope` and intern
  its result once per distinct input set, through a memo from input id to
  output id for the call. `mark_substituted_tagged` keeps one memo for its
  whole walk: a `ScopeAddition<'gc>` (`Cx::scope_addition`,
  `add_scope_copying`, `alloc_identifier_adding_scope`), branded with the
  context's lifetime as `Cx` is. Each memo lives beneath a context, where
  nothing collects (#702, #707), so no id it holds is freed while it lives.
  `rename_identifier_tagged` and the desugarer's `rewrite_refs` intern per
  allocation.
- **Behind a `HeapTable`** since 5e.2 (#1057, §4.1); a plain field under the
  heap's borrow until then (decision 18 on #782). `get_identifier_data`
  answers a clone of the set, and a walk that only looks at one does so
  inside the access (`Heap::with_identifier_data`), with no clone.
- **Check builds.** A free entry holds the empty set, which no live entry but
  id 0 holds, so in debug and `gc-check` builds a read of one panics: an
  identifier the sweep freed, or an id kept past a collection, as #621's
  checks do for a freed slot.
- **Charged** (M3). An identifier's slot is charged nothing for its set. The
  table charges what it holds beyond the empty set's entry as external bytes
  (its entries, the index, the free list, and each spilled set twice, for its
  entry and its index key), as it grows, and gives them back as the sweep
  frees sets and it shrinks, before the sweep reads the external bytes to set
  L. A table of the empty set alone charges nothing. `(gc-stats)`'s
  `scope-sets` counts its sets (§6).

The sentinels (`heap/trace_sentinels.rs`) hold it: a set only one identifier
carries keeps its id and contents across a collection
(`an_identifiers_scope_set_lives_with_it`, which fails with the identifier's
arm recording nothing); a set no identifier carries is recycled, and the next
set interned takes its id, asserted equal, since a set id carries no
generation stamp (`a_scope_set_no_identifier_carries_is_recycled`); id 0 is
never recycled (`the_empty_scope_set_is_never_recycled`); and a check build
refuses a free entry (`a_check_build_refuses_a_free_scope_set`). Through the
CLI, `gc_shared_tests!`' `a_live_macros_literals_keep_their_scope_sets` reads
`scope-sets` above its base while the `def-getter` shape's macros live, and
at it once they are gone.

### 9.10 Macro-introduced definitions, and who carries a scope (#789, 5c.9)

A top-level definition a macro introduces, `(define state 0)` in a template,
is one per expansion, and a program that expands the macro again has no way
left to name the last one. Since 5c.9 (#1055) a collection drops each that
nothing reaches, on both backends (the owner's ruling (b) of 2026-12-22 on
O2). By the same rule it drops the keywords at top level that only scopes
reach: a splicing `let-syntax`'s, and since #1448 one that a macro introduces,
`(define-syntax helper …)` in a template. `PRD/GC_PRD.md` §11.6 has the two
ways to reach one:

- **by its record**: a unit's link table, a macro object's carried relink, a
  linked node of the tree-walker's code. The holder's trace marks the record
  as it marks any;
- **by its scopes**: a reference not compiled yet, which reaches a binder
  only if it carries the binder's newest scope (`ScopeSet::binds`, #1447).
  That of a definition a macro introduced is the scope of the expansion that
  introduced it (`ScopeSet::introducing_scope`). So a definition is named by
  a later form only while something live carries that scope.

**The rule is an ephemeron's, with the scope as key.** A namespace's trace
does not mark the record of a definition it holds weakly (`IntroducedGlobals`
for the VM's variables, a `ScopedBinding` with `weak` set for a keyword and for
the tree-walker's variables; §4.7): it
shows it to the marking with its introducing scope (`walks::introduced`).
The marking's watch (`ScopeWatch` in `heap/walks.rs`) marks it at once if a
live holder of the scope was met before, and otherwise when one is, from the
drain that follows every other queue. A definition's own scope set is a
binder's and is never reported, so what only its own value could name, a
recursive macro an expansion introduced or a procedure that calls itself, is
garbage, where a trace that marked every definition and asked afterwards
would find the macro carrying its own scope and keep it for good.

**What counts as a holder:** each set a marked identifier, or a marked macro
object's template scopes (below), keeps in the heap's scope-set table (§9.9),
reported where the set's bit is set; and each reference in the tree-walker's
live code. `CpsExpr`'s `Var`, `Set` and `Define` hold owned sets they
resolve at run time (`lookup_var_tagged`), outside the table, and
`ScopeSet`'s `Trace` reports them. The VM resolved the same reference at
compile time, to a record its link table holds. An environment's binders do
not count, since a binder names nothing. Nor do the sets the reader's
stages hold in Rust while they work on a form: they work beneath a context,
where nothing collects (§7), and keep none once the form is compiled.

**The pass** (`Heap::release_introduced`) runs once a major, after the marker
is done and before the census and every pruning pass read the marks. Each
namespace the marking walked that holds such definitions is on the watch's
list; `Environment::release_introduced` drops each entry whose record is
unmarked, with its identity, its name and its index entries, rebuilds an
index whose positions moved, and gives the bytes, the record's count and the
cell's back. The record and the cell are swept as any object. It is not in
the epilogue's step 6, where the PRD first put it, since the watch belongs
to the walk state, which the major holds until it returns. The verifier, the
census and every visitor that marks nothing see a definition as an ordinary
edge, so the walk after a verified collection fails if a dead entry is left;
and a check build asks the table once more, after its sweep, that no set it
kept holds the introducing scope of a definition that went.

**What a program that introduces none pays:** a latch the heap sets with the
first weak definition (`Heap::holds_introduced`) decides whether a marking
has a watch at all. With one, a marking adds each distinct scope of each
marked set to a hash set. On the tree-walker, whose code is where scoped
references are many, a whole collection costs 0.45% more instructions with
the base libraries loaded and 2.3% with twenty-five libraries, whose code
holds about 7,100 scoped references in 193,000 nodes (macOS arm64,
2026-12-22); the mutator's code is untouched.

**What stays.** A name that the use gives to the macro, `counter` in
`(define-counter counter)`, is bound by that name, in one slot that each such
expansion writes over, so the last definition stays, as the program's own
would. Until #1448 this held for a keyword under a name of the template's too.
A renamed global, `state #12`, is in no slot, so a read by that name through
`Environment::get` finds nothing; only code compiled in the expansion names
it. Where the code of its own expansion calls it, a renamed global bound to
a primitive takes no fast path, since the VM's compiler keys those on slots.
A program that uses the library's macro names its record, and has one.

**The report.** `Heap::scope_is_carried(ScopeId)` is GC stage 4c.3's (#789)
answer to the second test, true when a set the table holds contains the
scope. It is raw, Rust only, with no Scheme surface and no `(gc-stats)` key,
and is computed when asked, by a scan of the table's entries
(`ScopeSetTable::carries`; a free entry holds the empty set, so the scan
needs no free-list test). 5c.9 was to be its consumer and is not: asked
after a marking, it could not tell a definition's own macro from another
holder, and it does not count the tree-walker's code. The tests read it, and
a check build's assertion above reads the same table.

- **The macro object's set.** A compiled macro holds scopes off the heap: its
  `definition_scopes`, each `Template::Symbol` identifier's scopes, the sets
  of the identifiers it inherited from an enclosing expansion
  (`inherited_identifiers`) and the scopes of its `foreign_expansions`.
  `CompiledMacro::template_scopes` takes their union, and
  `Heap::alloc_macro_with_relinks`, which every allocator of a macro object
  reaches, interns it once. Its id is a word of the object,
  beside its literals and not in the body, so that 4g's item could move the
  body into 4f's `HostPayloadTable` without touching it, as 4g.8 did
  (#1026). The word's role is `entry`, so a marking sets the set's bit as it
  sets an identifier's (`note_entries`, §4.3),
  so the set lives exactly as long as the macro. A macro whose templates hold
  no scope, as one written at top level, takes id 0 and costs nothing; the
  others' sets are charged with the table's (§9.9).
- **Conservative between collections.** A set no live holder carries any
  more counts in the report until a collection frees it. Until stage 7 every
  collection is whole-heap. From stage 7 a minor marks young sets only, and
  the pass runs after a major alone (`PRD/GC_PRD.md` §9.9 step 6).
- **No expansion scope hides in a template's own sets.** The template sets
  are counted anyway (decision 19), so the report is conservative whatever
  they hold; and no program needs them for an expansion scope, by three
  steps, each checked against the code at #789:
  1. A reference reaches a binder by its scopes only if it carries the
     binder's newest one: `scope_resolve::Choice` asks `ScopeSet::binds` of
     every binding, and the desugarer, the VM's `alpha_rename` and the
     tree-walker's lookups all resolve through it. (Until #1447 a reference
     had to carry all of the binder's scopes.) A binder at `{}` is reached
     by name, with nothing to carry; an early-bound or relinked reference
     (#438, #837) and VM code reach the record, which the link tables answer
     for.
  2. The newest scope of an introduced top-level binder is that of the
     expansion that introduced it: the expander mints one `macro_scope` per
     expansion and flips it onto every identifier the template introduced,
     and the binder is filed at its own scopes, less only a splicing
     `let-syntax`'s (`spliced_definition_scopes`), which the desugarer mints. A
     non-splicing `let-syntax` or `letrec-syntax` body defines into a frame
     of its own, not the namespace, so its definitions are no records here.
  3. A template's own sets are binding scopes, and the other two places copy
     the literals: `definition_scopes` is the desugarer's `current_scopes`
     where the macro is defined, or that with the `let-syntax`'s scope or a
     fresh transformer scope, and `current_scopes` starts empty and grows
     only by scopes the desugarer mints (a lambda's body, a `define`
     shorthand's body, a `let-syntax` or `letrec-syntax`, a `let-syntax`
     transformer), while expansion scopes are minted only by the expander
     (`ScopeId::fresh_expansion`, odd numbers since #1447, from the one
     counter); a `Template::Symbol`'s identifier
     carries `definition_scopes` or nothing (`compile_template_node`);
     `inherited_identifiers` records the scopes of exactly the identifier
     the same branch puts in the literal vector (the substituted-identifier
     case); and `foreign_expansions` keeps only scopes found in those sets
     (`foreign_expansions_carried_by`).

  So an expansion scope that a live macro's expansion puts on a reference
  comes from one of its literals, whose set the table holds while the macro
  lives. The closest shape (below) reaches the user's binding through a
  `Template::Symbol` under a non-empty definition scope and the introduced
  one through a literal.

The tests. Core's sentinel `a_macros_template_scopes_live_with_it` builds a
`CompiledMacro` by a literal with four scopes, each in exactly one of the
four places, and checks each carried while the macro is rooted, its set's id
kept across the collection, and each uncarried once the macro is swept; it
fails with the arm's mark deleted (#164's rule). `introduced.rs`'s tests hold
the rule over both backends' entries, built by hand: each kind of holder
keeps a definition whichever the marking meets first, a chain of definitions
is followed, a macro that names itself goes, a definition its bare name
reaches and a frame's stay, and the charges, counts and indexes are what is
left. `hygiene_matrix.rs` holds
it in programs, on both backends:
`an_introduced_definitions_scope_is_carried_while_its_templates_live` (the
`def-getter` shape: there while a macro names it, gone once both are rebound
and collected); `the_closest_shape_answers_and_its_introduced_scope_is_carried`
(`(user 42)`); `tree_walker_code_keeps_the_definition_it_reaches`, where no
macro is left and a procedure is: the VM's holds the record, the
tree-walker's code the scope, and each keeps its definition until the
procedure goes; `the_three_cases_of_relinked_definitions_are_released`, #837's
three; and `a_definition_run_again_after_a_collection_is_the_binding_its_code_reads`,
where a continuation runs a form's `define` twice with a collection between.
`hidden-define` in the steady-state lane holds the counts level.

### 9.11 Syntax objects and their binders (#1640)

The expander that `PRD/macro/SYNTAX_CASE_DESIGN.md` plans works on *syntax
objects*. It stands in `patina-frontend/src/expander/`, beside the one in use, and runs where `PATINA_EXPANDER=walk`
asks for it. What it works on is in core: the object (`heap/block_syntax.rs`), the table of the sets of scopes that
objects carry (`heap/syntax_sets.rs`), the table of binders
(`heap/binders.rs`), and the operations on the three, on a context
(`heap/cx/syntax.rs`). The two tables are one field of the heap, `syntax`,
behind a `HeapTable`, since a lookup reads both. §9.9's table and §9.10's rule
are today's expander's, and do not change.

- **A set is its newest scope and the id of the rest**, so that a scope more is
  one entry more, however deep the code is (#667). An entry names the set of its
  marks alone too, an entry of the same table. Marking an object sets the bits of
  its two sets, its scopes and its pending change, in `MarkBits::syntax_sets`, by
  `note_entries`, and the walk state's drain then follows each set's rest and its
  marks in a loop (`walks::carry_chain`): a chain is as long as the code is deep.
- **A binder is an ephemeron whose key is its scope**, as an introduced
  definition of today's is (§9.10), and the same watch serves both: what a binder
  is bound to waits for its scope, and is marked when a live object is found to
  carry it. So a macro that holds the only identifiers with its own scope goes.
  `Heap::release_binders` drops the binders whose scope no live object carries.
  It runs with `release_introduced`, before the sets are swept, because a binder
  that stays keeps the set of its marks. That keeps the number and carries
  nothing: a definition that a macro introduced is filed under its step's mark,
  which would keep it for good. Such a binder is bound to a pair of the
  namespace's specifier and the definition's name, and the namespace has the
  definition under that name and its marks, so §9.10's rule is for it as it
  is for today's: the same watch finds its scope on a live object. A marking has a watch where the heap has a
  binder, as where it has an introduced definition.
- **The object's two words of ids**: the header's payload and a word whose role
  is `entry`, which hold the two sets' ids and the location's. The document
  tables' renumbering (§4.5) goes over the live syntax objects as well as the
  identifiers.
- **Ids stay in core, beneath a context**, as a `ScopeSetId` does. A scope's
  number is never used again. The low two bits of a `ScopeId` say what it is, and
  §9.10's odd ones are marks here too.
- **Names are Rust strings**, since the intern table is weak (§9.2).
- **A library's forms wait behind handles.** The new expander reads all forms of
  a library before it finishes the first. Its loader may collect before each
  that is read, and runs each before the next is finished. So what is left of a form is no value of
  a context then: it is an object of its syntax and one of its surroundings,
  each behind an `Owned` (`Cx::hold_syntax`), which roots it until the loader
  has taken the form or has let go of the library
  (`patina-frontend/src/expander/library.rs`). The handles carry the scopes of
  what the library's macros introduced, and so its binders, which the registry's
  entry does for the forms of today's expander.
- **Charged** (M3): both tables, as external bytes, as they grow and shrink.

The tests: `syntax_object_fields_and_entries`, `a_binder_lives_while_its_scope_is_carried`
and `a_binders_marks_stay_its_own` among the sentinels;
`a_handle_keeps_the_scopes_of_any_syntax`;
`syntax_objects_and_binders_mark_the_same` holds a major to the marking by
rounds; and `syntax_sequences_get_the_models_answers` replays random sequences,
with collections in them, for which a model in Python gave the answers.

## 10. Staging

The first collector was built in PRs #4–#11 and #19 (merged 2026-07-31 to
2026-08-05), gated at runtime rather than by a Cargo feature (§6), and
always on since #11. The stages since are the redesign's: `PRD/GC_PRD.md` §19
plans them, and #647 tracks them, with each stage's exit check.

Why the first collector traced every kind from the start, where P6 had pairs
and vectors first: the tracer must understand every kind *anyway* to be safe,
since an untraced one that holds a value is a use-after-free, not a smaller
scope. The stress lane is the real safety net.

---

## 11. Testing Strategy

1. **Differential lanes:** a run that collects must be bit-identical to one
   under `PATINA_GC=0`; `PATINA_GC_STRESS` must produce identical output
   on the full chibi suite for **both** backends, at 1 on the VM and at 7 on
   the tree-walker, which polls several times as often. Tree-walker:
   ```bash
   S=(-A test-lib scheme_tests/chibi/r7rs-tests.scm)   # (chibi test) is supplied, not bundled
   PATINA_GC=0 ./target/release/patina --tree-walker "${S[@]}" > base.txt 2>&1
   PATINA_GC_STRESS=7 ./target/release/patina --tree-walker "${S[@]}" > stress.txt 2>&1
   grep -qE '^1226 out of 1226 .*tests passed' base.txt \
     || echo "suite did not run in full — the diff below proves nothing"
   diff base.txt stress.txt   # must be empty
   ```
   The `grep` is not decoration. This is an *equality* check, so it passes
   hardest when both sides fail identically: drop the `-A` and patina reports
   `Library (chibi test) not found`, keeps going, and exits 0 with the same
   4537 lines each time — an empty diff that tested no GC behaviour.
   The pattern is anchored and pins the count for the same reason
   `run_chibi_tests.sh` pins `EXPECTED_TOTAL`: an aborted run still prints an
   *indented* per-section tally, and `(chibi test)` honours `TEST_FILTER`, so
   "a tally exists" is satisfied by a two-assertion run.
   `scripts/run_gc_differential.sh` asserts the same thing, the same way, and
   `2>&1` matches what it actually compares.
   Run the stress lane in a **debug build too**, not just release. Release
   tolerates a use-after-free silently (the freed granules read back as
   whatever is there, and it surfaces later as a confusing type error at an
   unrelated call site); the debug build panics at the exact accessor with the
   address, and the backtrace names the code that lost the root. The VM
   integration's missed library-loading guard (#6) was diagnosed this way in
   one run.
2. **Stale references (check builds):** a freed granule holds poison and a
   reference carries its granule's stamp, and the accessors, the marker and the
   verifier refuse a reference whose stamp is not its granule's (#621, §4.5).
   Any missed root becomes a deterministic panic under stress, not a
   heisenbug. It runs in debug builds and in release `gc-check` ones.
3. **Reclamation proofs:** cycle tests (`set-cdr!` self-loop, closure
   capturing its own env, `call/cc` captured and dropped); plateau tests
   (allocate and drop in a loop; assert that `committed-bytes` stabilizes).
   Each proof requires `bytes-reclaimed` to have grown across its workload
   (#606), which only a collection does — one that freed something, or on
   the tree-walker one that took captured frames out of the frame account
   (#991) — so none can pass without collecting; `scripts/run_gc_differential.sh`'s default-mode
   proof churns 160 MB of vectors in 20,000 allocations, which a count
   trigger would not have collected on at all.
4. **Pause/overhead:** interleaved A/B benchmark runs (main / branch / main)
   per the project's established methodology; record `GcStats.last_pause_micros`
   distribution on allocation-heavy benchmarks.
5. **No free slot is marked (debug):** the arenas' sweep asserted it of its
   free list (#621), until 5e.1 (#1057) deleted them. The blocks' marker
   refuses a reference to a freed object where it meets it (item 13).
6. **Retired registers are `DEAD_SLOT` (#625, GC_PRD §11.1 invariant 3):** in
   every check build, register retirement (§5.2) writes
   `TaggedValue::DEAD_SLOT` rather than `UNSPECIFIED` into each register its
   frame's per-pc map calls dead, at a collection, as its walk of the frames
   passes the register (#906), and at a continuation capture, in the copy,
   with the copy's hole; and a push writes it into each register of its window that no
   argument or operand writes, a tail call's, a self tail call's and a
   stub restart's reused window included (#714). A plain release build
   writes `NULL` there, but for the window of a call, a tail call and a self
   tail call, which it does not fill (#714's Q-4d3-1, ruled 2026-11-26, and
   D5 (c) of `PRD/JIT_PRD.md`, ruled 2026-12-27).
   Every read of a register checks for it: the dispatch loop's
   `Running::get`, which an instruction's operands go through, a call's
   arguments among them, and `VmState::reg_at` outside the loop (`read of a
   retired register as an instruction's operand`); a rest list's arguments,
   which are read where the list is made (`rest_list`: `... as a call's
   argument`); and
   `store_args_in_window`, for arguments read out by any other path. The heap
   refuses to store one, as a second line behind those reads: its mutators
   (`set_car`, `set_cdr`, `vector_set`, a cell write and a closure's
   free-variable write) and the constructors the VM moves register values
   through (`alloc_pair`, and so a rest list; `alloc_vector`; `AllocCell`'s
   cell; `MakeClosure`'s captures) panic with `store of a retired register
   into a ...` (`check_storable` in `heap/mod.rs`). So a map that calls a live register dead panics at
   the read, where with `UNSPECIFIED` the program went wrong at an unrelated
   instruction, or not at all. Readers that only display registers (the step
   tracer, its watchpoints, the datum writer, `debug_format`) render it
   `#<dead>`; `--dump` disassembles without running, so it shows no register
   values. A plain release build writes `UNSPECIFIED` and checks
   nothing. Controls: `crates/patina-tests/tests/retired_registers.rs`, which
   drops the highest live register from every map with patina-vm's
   test-only switch (`test_support::DropHighestLive`, under its
   `test-support` feature, which only patina-tests' dev-dependencies
   enable), and reads, in hand-assembled code, a register a
   push filled (`test_support::read_an_unwritten_register`, #714); and the
   store controls in `heap/check.rs`; the release GC lane runs both. The
   check sees a wrong map only at a pc where a collection or a capture
   happens, which is why item 7 exists. The opposite mistake is refused too
   (#1410): a map that names a register nothing has written. The compiler
   checks each body for one (`Liveness::assert_written`), and a walk of the
   frames panics where a register its map names holds `DEAD_SLOT`
   (`gc_roots::assert_no_dead_slot`; controls beside each). Beside these, a frame at a pc
   whose code has no map at all, `0xFFFF` in its index (#905, GC_PRD §11.1
   invariants 2 and 5): the walk panics there in every check build,
   naming the code, the pc and the instruction before it, since the
   compiler missed a suspension point; a plain release build keeps every
   register of the frame. Its control, in the same file, collects over a
   hand-built frame at such a pc (`test_support::
   collect_with_a_frame_at_an_unmapped_pc`).
7. **Zeal lane (#625):** `scripts/run_gc_zeal.sh` runs the files of
   `crates/patina-tests/tests/scheme/control/` except `tail-recursion.scm`
   under `PATINA_GC_ZEAL=entry` (§6), on both backends, in a check build,
   and requires each to be byte-identical to GC-off, to exit 0 and to have
   collected. Zeal collects at every outermost safe point, so it checks the
   maps at each pc a collection can run at. Stress at 1 collects there too
   since 5e.4 (#1057), when it left counting allocations for counting polls;
   what this lane has beside it is the verifier around every collection
   (`major`, below), whose cost keeps it on that subset, in CI's
   `gc-zeal.yml`, path-filtered and weekly (docs/TEST_ORGANIZATION.md, "GC
   lanes"). The
   VM learns that a collection ran from `maybe_collect`'s answer, not from the
   carrier, to which zeal posts again before the collection returns:
   `finished_forms_release_code.rs` under zeal fails without it, since no
   finished form's code would be let go (#338). The positive control for the
   mode itself is `crates/patina-repl/tests/gc_zeal.rs`: a loop that
   allocates nothing collects at least once an iteration under zeal and
   never by the default trigger, on both backends. That test runs in `ci.yml`,
   not against the lane's binary, and the lane's check that each file
   collected cannot see a binary that ignores the variable, since a control
   file can collect under the default GC too (`cps-features.scm` does once;
   before the byte trigger every one did, while it loaded SRFI 64); so the
   script first runs the same loop on its binary, on both
   backends, and fails unless it collects at least 1000 times across its
   1000 iterations under zeal and fewer than 100 with no GC variable set.

   **Zeal-major and the verifier (5a.9 on #1053).** `PATINA_GC_ZEAL=major`
   collects as `entry` does, with the verifier on before and after every
   collection (Q-Z1 (b), the owner's ruling of 2026-12-15), and the lane
   runs under it with `scripts/run_gc_zeal.sh BINARY major`. The verifier
   (`crates/patina-core/src/heap/verify.rs`) walks, from the providers the
   collection is lent and the heap's own roots, every word they report and,
   under `PATINA_GC_VERIFY`, every object they reach, by the hand-written
   trace and a walk state with no frame account, so it re-stamps no
   frame (#991). It checks that each reference names a live object of the
   blocks, by its stamp and its granule's metadata: a freed object, or a word
   outside the heap's data, is a violation. Before the collection a
   failure is a reference the mutator kept past its object's death, which
   the marker's checks would report too once marking reached it, here with
   its holder named; after it, a reference the marking missed and the
   sweep freed while something reachable still names it, which the
   accessors would report only when the program read it. It traces as the
   marker does, so a field the trace omits it omits too; the sentinels
   (item 8) guard that. On a generational heap it also checks, before the
   collection, that the write barrier logged every young object an old one
   holds (§4.8). Each verdict has a control in
   `heap/verify.rs`'s tests, from a root, a field and a frame, and the
   driver's two placements each have one (a root the marking misses, and
   its twin with the verifier off, which runs clean). The same walk over
   `patina-gc`'s blocks (`patina_gc::verify`, start granules, `END` bits,
   invariant W, live counts) is not run on core's heap yet: core's walk
   checks each pair's word since pairs moved (5b.5, #1054), and a later
   item of #1054 joins the block walk.
   `hygiene_matrix.rs`'s
   `an_introduced_definition_only_templates_reach_survives_zeal_major` runs
   GC_PRD §17.4's `def-getter` shape under zeal-major on both backends,
   which 5c.9's reclaiming of introduced definitions is held to.
8. **Every traced field named, and tested with a sentinel (#623, §5.4).**
   The differential and zeal lanes see a missed trace edge only when no
   other path reaches the value; #47's `resume` was also stored in the
   traced `captured_cont_env` and went unseen for 1.6 days. So every trace
   function destructures its struct by name (`scripts/check_gc_trace_names.py`
   in CI), and every traced struct has a sentinel test with a value reachable
   only through each field. Each sentinel test fails with its field's trace
   line deleted; that break-test was run for every traced field, and for
   each branch of the pattern, template and expression-literal walks, when
   the tests landed.
9. **Stress beyond the chibi suite, and every run collected (#626).** The
   differential lanes run one suite through the CLI; #130 needed an
   ephemeron holding a continuation, which that suite never builds, and
   #605 and #620 are reachable only through the embedding API. So two more
   lanes run under stress in a check build. Per pull request,
   `scripts/run_gc_stress_tests.sh` runs seventeen `cargo test` targets that
   drive the collector, control flow and library loading from Rust at
   `PATINA_GC_STRESS=3`, but the five that poll most at 13 or 101, and
   `scheme_suite.rs` at 32749 (one of its files,
   `srfi/regex-graphemes.scm`, polls hundreds of millions of times), in a
   debug build. Nightly,
   `scripts/run_larceny_gc_stress.sh` runs Larceny's suites (R7RS and
   `(r6rs ...)`, on both backends) in the release `gc-check` build, each
   suite at its own interval, and holds each tally to
   `scheme_tests/reports/larceny_gc_stress.tsv`. A lane that passes without
   collecting has tested nothing, and four have (#5, #164, #200, #201), so
   each run must also collect: every process asked by
   `PATINA_GC_COUNT_DIR` writes `gc-count.<pid>` into that directory, one
   line naming the mode its environment selects, the backends it has made
   and the collections it has run, rewritten at every collection, since
   neither a test binary nor the CLI (which leaves through `process::exit`)
   has a hook at its end. Each lane requires a record from every run, under
   its interval, with at least the run's pinned minimum, half the
   deterministic count measured when it was pinned; the per-PR lane also
   refuses more than twice that count, and any number of tests but the pinned
   one, so that a row cannot fall behind its target (#877), and the nightly lane
   requires its job's backend. The positive controls
   (docs/TEST_ORGANIZATION.md, "GC lanes"): with the variable kept from the
   process, every target passes its tests and fails the lane on its record;
   a filtered run fails the per-PR lane on each target's pinned test count,
   and a changed pinned tally the nightly lane; and a library load without
   its deferral failed both, #6's shape. The literal shape, `ParsedLibrary`
   without its `GcDeferGuard::holding`, failed nine of the thirteen targets
   with a use-after-free (that section names them), but not the VM's Larceny
   suites, whose library bodies also ran inside `VmState::with_globals`'
   guard; without that one as well, every suite panicked at bootstrap. Since
   #677 a load is rooted rather than deferred, and the shape is a load whose
   registry entry roots nothing: every per-PR target then fails, most at
   bootstrap, where `(scheme base)`'s load now collects.
   `scripts/tests/test_gc_stress_lanes.py` keeps the failure paths of both
   scripts under test against fake binaries. `docs/TEST_ORGANIZATION.md`,
   "GC lanes", has each lane's interval and budget.
10. **The conformance suite (5a.8, #1053; `PRD/GC_PRD.md` §14).**
   `crates/patina-gc/src/conformance/` holds the entries every collector
   over a model must pass, run on three collectors over `TestModel`:
   `MarkRegion`, `NullGc`, which frees nothing and so never reports a
   collection complete, and a reference collector that marks by a search
   and resolves ephemerons and payloads in rounds, sharing no tracing code
   with the marker. Each entry builds a heap, works out by a search over
   the graph it built what a collection must keep, collects, and checks
   soundness (nothing reached is freed, broken or queued) and, for a
   collection that reports itself complete, completeness (what it keeps,
   breaks and queues is exactly what the search says). The entries are
   random graphs, allocation and tracing, large objects (5d.1, #1056; one
   vector in eight of the random graphs is one too), live and dead ephemerons,
   canonical keys (5c.12, #1055: an ephemeron never breaks for a key that
   can be made again as the same object, a name of the model's, which its
   `held_keys:` clause holds as core's holds an interned symbol, or an
   immortal object), an ephemeron chain, host payloads, the finalization drain and two
   mutators. The one about a minor is written and ignored until stage 7.
   Core's `MarkRegion<CoreModel>` is not among the collectors (§4):
   `heap::fixpoint_tests` holds it to `mark_by_rounds` followed by core's
   classification and sweep.
11. **Miri (5a.0.4 and 5a.10, #1053).** `scripts/run_miri_core_subset.sh`
   runs `patina-gc`'s unit tests and the `patina-core` modules that hold
   `unsafe` code under Miri, with strict provenance, under Stacked Borrows
   or Tree Borrows, each part held to pinned counts. CI's `miri` job runs it
   on every pull request (`docs/TEST_ORGANIZATION.md`, "Miri over the
   collector's unsafe code").
12. **The soak (5a.13, #1053; `PRD/GC_PRD.md` §17.4).** `scripts/run_soak.py`
   feeds the REPL rounds of top-level forms for an hour on each backend and
   slope-tests L after every major, nightly (`docs/TEST_ORGANIZATION.md`,
   "The soak").
13. **Poison under lazy sweep (5b.1, #1054; `PRD/GC_PRD.md` §16).** The
   lazy sweep leaves a dead object's words readable until its hole is
   reused, so a stale reference to a block object would read old contents
   with nothing to say so. In check builds (debug and
   `gc-check`), the end of each major's pause runs a poisoning sweep
   (`Spaces::poison_free`): every granule of a small-object block that no
   live object covers, by the lazy sweep's own rule (a start granule of the
   epoch runs to its first `END`), and every granule of a free block, is
   filled with `GC_POISON` (`patina_gc::GC_POISON`, core's special of the
   same bits). It writes data only; the metadata the lazy sweep and the
   allocator read is left as it is, and an allocation writes every word of
   its object. The marker refuses the poison in check builds: a value
   field, a tail or an ephemeron's key or datum that reads `GC_POISON`
   panics, as does a reference that validation refuses whose word 0 is
   `GC_POISON` (a stale headered reference, whose header the sweep
   poisoned). The verifier reports a reached `GC_POISON` or `DEAD_SLOT`
   word as `Violation::Poison`. The sweep and its checks run on core's
   pairs since they moved into blocks (5b.5, #1054), and their controls on
   `TestModel` and on core's pairs (`heap::check`, `heap::block_pairs`).
   Before the classification, the quarantine (`Spaces::quarantine`) holds
   every granule the major freed out of reuse for two collections. It uses
   the two `STATE`s release builds never write: a free granule whose words
   are not both `GC_POISON` held an object this major freed and enters as
   `STATE_QUARANTINED`; the next major ages it to `STATE_QUARANTINED_OLD`,
   and the one after releases it to 0. The lazy sweep passes a held granule
   without taking or zeroing it, and classification counts it as occupied,
   so a block of garbage is free at the third major after its objects died.
   A fresh block is poisoned when it is taken, so that only what an object
   held enters. The poison is written as one copy per fresh block and per
   free run, from a static block of it, and the quarantine reads a
   granule's words through its block's pointer: a word at a time through
   checked slots, the three took core's Miri subset from 392 s to 1335 s
   once every core heap claimed a block (5b.5, #1054). At the end of a
   major's sweep (its last slice since 5e.5), a heap that asked for it
   (`Spaces::set_protect_free_runs`; core's `PATINA_GC_PROTECT_FREE=1`,
   which the zeal lane sets) protects `PROT_NONE` the data of every 4 MiB
   run of blocks that are all free (`RUN_BLOCKS`), flagging its blocks
   `PROTECTED`: the poisoning sweep skips them, and the take of any block of
   the run lifts the protection of all. The poison and the quarantine see a
   stale reference for two collections only, two allocations at stress
   interval 1, so check builds also stamp a block reference (5b.1's third
   pull request; ruling T2-1 (a) on #1052). A check build's carve holds a
   generation of 2 B per granule after the block table, in the same
   reservation (the owner's ruling of 2026-12-18 on #1054): 107 blocks of
   4 MiB against a release build's 120, and the `metadata-bytes` key does
   not count it. A granule's stamp runs 1 to 65,535 and back to 1, never 0,
   the table holding it less one, so a fresh page is generation 1 and a
   word no allocator stamped is stale. `Regions::stamped` sets a new
   reference's bits 48–63 to its granule's stamp, which `Address::of_word`
   and so `HeapSlot` mask; a granule moves to its next generation where it
   enters the quarantine (`Regions::next_generation`), as #621's sweep
   bumps a freed slot. The marker refuses a reference whose stamp is not
   its granule's, on a strong edge or an
   ephemeron's key, where the granule's word 0 is not `GC_POISON`: a
   granule in use by another object, which validation cannot tell from a
   live one (`Regions::refuse_stale_stamp`); a stale reference to poisoned
   granules is left to the poison's checks, which name what it reached. The
   verifier reports the same case as `Violation::Stale`, and
   `Regions::check_stamp` is the check core's pair accessors make once pairs
   are in blocks (5b.2). A release build carves no generations, stamps
   nothing and checks nothing.
   The large-object space's freed runs have each of these (5d.1, #1056). A
   run is filled with `GC_POISON` to its last word where it is freed, held
   out of reuse for two majors by a list of its own, and its start granule
   moved to its next generation. A reference to a page of the space where no
   run starts is refused with a panic, since nothing references the inside
   of an object: it is a stale one, whose pages a longer run has joined and
   whose word 0 is that run's. `PROT_NONE` covers what the recycle cache gave
   back to the pool, not what it keeps. The verifier walks a large object as
   any other, and reports one a major kept that nothing reaches as
   `Violation::UnreachedLarge`, since no block's live count holds it.

---

## 12. Relationship to Prior Plans

*History: what the design of 2026-07-31 kept of the plans before it. The
side mark bits, free lists, arenas and feature flag it names are gone.*

- **P6 (`PRD/TRACK_P_PERFORMANCE_PRD.md:147-156`):** this design keeps P6's
  core (side mark bits, sweep into existing free lists, non-moving, safe-point
  trigger, feature flag, stress lane) and extends it with: tree-walker as a
  first-class client (P6 was VM-driver-only), the `Collector`/`GcRoots`
  pluggability seam, tombstoning-as-cycle-breaker (§8), the full root
  inventory (§5 — P6's root list missed the continuation side tables' opacity,
  `CallFrame.closure`, `PENDING_ESCAPE`, tracer buffers, macro literals), and
  full-arena tracing from the start.
- **Archived `GC_DESIGN.md` (2026-02):** superseded; its `rust-gc` approach
  targeted the deleted `Value` enum. Its correctness criteria (cycle
  reclamation, no >20% regression, all tests pass) carry over.
