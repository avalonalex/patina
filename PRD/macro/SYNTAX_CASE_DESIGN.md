# Procedural Macros: Design Against the Macrological Fascicle

| | |
|---|---|
| Date | 2026-12-25, read against `main` at `4ce66894`, which is what *today* means here. The status, [Evidence](#evidence), [what stage 1 still gains](#what-stage-1-still-gains) and the lists of issues are of 2027-01-01 |
| Status | **The model and three pieces of stage 1 are built.** The model of the two sections that matter most is in `scripts/syntax_case/` since 2027-01-01, and the rules held. On that day the owner asked for the first piece, the syntax objects and the binder table, then for the second, the expander's walk ([#1640]), and for the third, which takes a library as one body ([#1628]). The new expander stands beside today's expander and runs only with `PATINA_EXPANDER=walk`. What the switch from one to the other had to settle was settled on 2027-01-02. The switch itself, and the rest of stage 1, wait for the owner's word. GC stage 5, which it waited for, closed on 2026-12-26 ([#1052]). The direction was decided on 2026-12-27. It replaces the plan of December 2025, which covered `syntax-case` alone |
| Specification | [The Macrological Fascicle](https://r7rs.org/large/fascicles/macro/1/), Public Draft #1 of 2 October 2024, called "the draft" here. Its [unstable version](https://florida.moe/r7rs/docbook/macrological-fascicle/unofficial-draft/) of 23 July 2026 was read beside it and settles one open point, the condition type of a violation. [The Procedural Fascicle](https://r7rs.org/large/fascicles/proc/1/), Public Draft #1 of 20 May 2026, is named where it says more about bodies |
| Work items | [#1620] tracks the stages. [#580] asks for a review of every fascicle. This is the one for macros, so #580 stays open. [#667] is the time that macros take in deep code. The stages get issues of their own when they start |
| Decisions | Twelve of fifteen were made on 2026-12-27. Three are open, 3, 5 and 10, and none of them holds up stage 1: [Decisions for the Owner](#decisions-for-the-owner) |

**Contents.**
[Summary](#summary) ·
[What the Draft Asks For](#what-the-draft-asks-for) ·
[What Is There Today](#what-is-there-today) ·
[Hygiene Model](#hygiene-model) ·
[Syntax Objects](#syntax-objects) ·
[Expansion](#expansion) ·
[`ExpansionContext`](#expansioncontext) ·
[Resolve Once, Before the Backends](#resolve-once-before-the-backends) ·
[Forms and Libraries](#forms-and-libraries) ·
[Order of Work](#order-of-work) ·
[Acceptance](#acceptance) ·
[Decisions for the Owner](#decisions-for-the-owner) ·
[Backward Compatibility](#backward-compatibility) ·
[Scoped Relinking, Sized](#scoped-relinking-sized) (record) ·
[Deferred Mechanization (H5)](#deferred-mechanization-at-the-syntax-case-boundary-h5) ·
[References](#references)

**Ways to read.** *Owner:* the summary and the decisions. *Somebody who builds a
stage:* its row in [Order of Work](#order-of-work) and the sections the row
names. *Somebody who fixes hygiene in today's expander:* the hygiene model.

## Summary

The Macrological Fascicle specifies the macro system of R7RS-large:
`syntax-case`, transformers that are ordinary procedures, syntax objects, syntax
parameters, identifier properties, and the order in which a body is expanded. It
defines 30 forms and procedures. Patina has seven of them, those around
`syntax-rules`.

**What it gives.** A macro can run ordinary Scheme while it expands: look into
its argument, compare identifiers, or make the name `make-point` out of `point`.
No library here uses `syntax-case` yet. What programs were to gain first was that
`syntax-rules` gives the right answers, and stays fast in deep code. Most of the
right answers have come already, in today's expander: see [What stage 1 still
gains](#what-stage-1-still-gains).

**What it costs.** The expander is written anew around today's pattern and
template engine, and there are two of them until stage 2 is done. `syntax-case`
itself comes in stage 4 of 6. Some programs that run today will be refused or
will answer differently ([Backward Compatibility](#backward-compatibility)).

Five points carry the design.

1. **The hygiene rule changes.** The earlier plan said that hygiene "remains
   unchanged". It could not. On 62 small `syntax-rules` programs in which names
   from the use and names from the macro meet, Patina answered 20 wrongly on
   both backends in December 2026, 12 of them without an error. A plain `do`
   loop at top level was refused if its variable was called `loop`, because
   Patina's own `do` uses that name. Chez, Racket, chibi and Gauche give the
   draft's answer to all 62. Since 2026-12-29 today's expander has the rule too
   ([#1447]), and no program that was tried since gets a wrong answer because of
   it. The new rule in one sentence: *a binder captures the identifiers that
   were `bound-identifier=?` to it when its scope was put on.* Two identifiers
   are `bound-identifier=?` if they have the same name and were written by the
   same macro step, or both by the program. A binder's scope is a number that
   the expander puts on everything in the region of the binder. See [Hygiene
   Model](#hygiene-model).
2. **The expander is written anew.** If an identifier has no scopes, today's
   desugarer and macro expander take it to be written at the place they are just
   expanding. They do so in 22 places. A transformer breaks that, because it can
   put any identifier anywhere. The draft's introduction, too, calls replacing
   an expander easier in practice than adapting one. The new expander is built
   beside the old one and takes over when the two agree, except where the old
   one is wrong.
3. **A body is expanded from left to right, and no form twice.** Definitions and
   keywords are found first, right sides are expanded afterwards. A library is
   one body. See [Expansion](#expansion).
4. **Transformers run on the machine, never from Rust.** The expander stops at
   each call, and its state waits in an `ExpansionContext`, an object on the
   heap. On the VM this also ends the window in which an import inside a form
   loads its libraries with no collection at all ([#826]). On the tree-walker
   that window stays, as ruled. See [`ExpansionContext`](#expansioncontext).
5. **Each name is resolved once.** The expander knows every binding, so it hands
   both backends resolved code, and their own lookups by scope go away. See
   [Resolve Once](#resolve-once-before-the-backends).

Points 2, 4 and 5 are not built. Today's expander has the lookup rule of point 1,
and the order of point 3 in a procedure's body. The rules were tried in two
models, of which the second is in the repository, and in a throwaway copy of the
code. [Evidence](#evidence) says what was run and what was not.

## What the Draft Asks For

Read for this design, the draft comes to 150 requirements, 129 of them musts.
The others are options, things it leaves undefined, and open editorial notes.

| Part of the draft | Musts | Met | In part | Missing |
|---|---|---|---|---|
| Introduction and conventions | 7 | 0 | 2 | 5 |
| 1. Hygiene | 7 | 1 | 4 | 2 |
| 2.1–2.2. Transformers, binding forms | 19 | 11 | 2 | 6 |
| 2.3–2.5. Syntax parameters, variable transformers, identifier properties | 18 | 1 | 0 | 17 |
| 2.6–2.7. Order of expansion, phases | 15 | 6 | 1 | 8 |
| 3. Syntax objects | 16 | 0 | 0 | 16 |
| 4. `syntax-case`, `syntax`, `quasisyntax`, `with-syntax` | 33 | 7 | 9 | 17 |
| 5. `syntax-rules`, `identifier-syntax`, errors; the appendix | 14 | 2 | 6 | 6 |
| **All** | **129** | **28** | **24** | **77** |

Chapter 4 looks better than it is. None of its forms exists. A must counts as
met there if today's `syntax-rules` already does what the draft asks of patterns
and templates.

### Rules that shape the design

- **What a transformer gets and gives** (3). It gets one wrapped object. It may
  return any mix of pairs, vectors, wrapped objects and data that are not
  symbols, a circular one too. A bare symbol is never valid syntax.
- **Templates give real lists and vectors** (4.3). `#'(a x ...)` is a list up to
  its last part that holds a pattern variable, so `car` and `map` work on it. A
  vector is a real one if any of its parts holds one. The value of a pattern
  variable is put in as it is, without a copy.
- **A template sees the transformer's own variables** (3.1).
  `(let ((x 1)) (identifier-defined? #'x))` is `#t`.
- **Left to right, and no form twice** (2.6), as in point 3 above.
- **Phases are implicit** (2.7). The right side of a macro that is defined in
  phase *n* runs in phase *n*+1. Imported names and all keywords are there in
  every phase, a variable only in the phase that made it. An import cannot name
  a phase. R6RS programs do that, and this design reads it and ignores it.
- **Violations can be caught.** They are raised, with the condition type
  `&syntax`.
- **Properties belong to a name, not to its binding** (2.5), and an import
  brings them along.
- **Another model of hygiene is allowed** (1.2) if it has the same effect.
- **A name has to be imported before it is used** (2). A program in Patina sees
  all of `(scheme base)`, whatever it imports; a library does not. This stays.
  So `identifier-defined?` answers `#t` in a program for a name of
  `(scheme base)` that it did not import.

### Where the draft is open

| Question | The draft | This design |
|---|---|---|
| Is a bound identifier `free-identifier=?` to an unbound one of the same name? | says yes in one place and no in another (3.1, and [issue 398](https://codeberg.org/scheme/r7rs/issues/398)) | No, as its own example needs. Literals follow ([decision 4](#decisions-for-the-owner)) |
| What does `#'x` mean under a local `x` of the transformer? | the local `x`, by its example. A member of the working group would leave it open ([issue 404](https://codeberg.org/scheme/r7rs/issues/404)) | The local `x` |
| `datum->syntax` on a datum that already holds syntax objects | a Todo | They stay as they are |
| Sequences of different length under one ellipsis | silent ([issue 306](https://codeberg.org/scheme/r7rs/issues/306)) | A violation, as today |
| How does an extra ellipsis repeat? | an editorial note asks for clearer words (4.3) | [Decision 5](#decisions-for-the-owner) |
| Definitions after expressions in a body | allowed, tentatively. The Procedural Fascicle allows them too | Allowed, as today |
| A body that does not end with an expression | silent. A violation in the Procedural Fascicle (2.6) | Accepted, as today and as in chibi and Gauche. Its value is unspecified |
| The body of a program | left to a later fascicle | Form by form, as today |
| Definitions inside `syntax-parameterize` | not said, but its operand is a *body* (2.3) | Not seen outside it |
| A splicing form where no definition can stand, as in an operand | treated like `begin` (2.2), so a definition in it has no place | Like `let-syntax`, with a body of its own, as SRFI 188 says and as today |
| `include`, `cond-expand`, `define-values`, `define-record-type` | silent | The first two splice, the others are macros, as today. The forms of an included file count as written by the program, also when a macro wrote the `include`, as in chibi and Gauche |
| Which names does an `import` bind that a macro wrote? | silent | The program sees them, as today and as in Gauche and Guile |
| A variable used in another phase | undefined | A local one is a syntax error that says why. For the others see [Levels](#levels) |
| A definition that changes what an earlier form of its body meant, as in `(m a) (define (m x) x)` with an outer macro `m` | undefined (2.6) | A macro use that has been expanded stays as it is, as in the five other systems, and in Patina since 2026-12-29 ([#889]). A call is looked at again when the whole body is known ([A body](#a-body)) |
| A right side in `letrec-syntax` that needs one of the form's keywords while it is evaluated | undefined (2.2) | An error that the program can catch |
| A continuation that returns into a finished transformer call | undefined | An error that the program can catch |
| Properties and phases | a Todo (2.5) | A property is seen in every phase |
| `identifier-property` outside a transformer call | unspecified (2.5) | Works as inside one |
| A form of a body that reads a variable before its definition has run, as in `(let () (define y x) (define x 1) y)` | undefined (2.6) | As today: an unspecified value |
| The source position of a form | silent | [Decision 10](#decisions-for-the-owner) |

**The Procedural Fascicle** is not part of this plan, but it touches it. It
forbids two definitions of one name in a body, in a library and in a program
(2.3, [decision 7](#decisions-for-the-owner)), and a definition where only an
expression may stand ([decision 12](#decisions-for-the-owner)). It makes the
clauses of `cond`, `case`, `when` and `unless` bodies. And it adds
`define-alias`, a second name for a binding, which only an expander can make.
The binder table has room for it: an entry whose binding is another name's.

## What Is There Today

The reader makes pairs and identifier objects. The desugarer (in
`patina-frontend`, about 5,600 lines without its tests) expands macros and
lowers the result to `CoreExpr` in one recursive walk. `patina-macros` (about
6,200 lines) matches patterns and fills templates. Then each backend works out
once more which binding a name means.

| Part | In this design |
|---|---|
| Pattern matcher and template engine | Stay, with [repairs](#repairs-of-the-pattern-and-template-engine). `syntax-case` and `syntax` use them too |
| Scope ids and the table of scope sets ([#788]) | Stay. An id also tells its kind |
| The two flips around a macro step | Become a start and an end, at constant cost |
| Introduced definitions held weakly by their scope (`introduced.rs`, GC 5c.9) | Grow into the binder table |
| Binding records, placeholders and links ([#834], [#836], [#438]) | Stay. A resolved global carries its name and its home. The VM links it to its record when the code is linked, and the tree-walker looks it up when it runs, both as today |
| Suspended primitives: `resume_stub`, `load_stub`, `ResumePrimitive` | Stay. Expansion becomes one more user |
| The desugarer's recursive walk | Replaced by the new expander |
| The subset rule and its "ambiguous reference" error | Replaced by one lookup rule. Done in today's expander on 2026-12-29 ([#1447]) |
| Relinked identifiers ([#837]) | Replaced by the identifier's *home*. This sets aside the owner's ruling of 2026-11-20 (Q1 (a)), which kept the link out of the identifier ([decision 14](#decisions-for-the-owner)) |
| Lookups by scope in `alpha_rename.rs` and in the tree-walker's frames | Go |

## Hygiene Model

### Scopes, marks and ribs

An identifier is a name, a set of *scopes* and a *home*. Scopes are numbers from
one counter, so the larger of two is the newer. There are two kinds:

- a **mark** stands for one macro step, which is one call of a transformer.
  Every step has two of its own, a *start* and an *end*. They are the draft's
  time-stamps (1.2). The end is made when the transformer has returned, and it
  knows its start. `generate-identifier` makes an end too;
- a **rib** stands for one place that binds names: the formals of a `lambda`, a
  body, the keywords of a `let-syntax`, the pattern variables of a `syntax-case`
  clause.

The **home** is the namespace, a program's or a library's, in whose text the
identifier was written.

| What happens | What it does |
|---|---|
| A macro step | Puts its start on the whole use before the transformer sees it, and its end on the whole result. Where the end meets its own start, both are gone. So what came from the use leaves as it came, and what the transformer introduced leaves with the end. An identifier of the use that the transformer keeps for a later call has the start |
| A binding form | Puts a fresh rib on its binders and on the region where they are visible |
| A body | Puts a fresh rib on each of its forms at the start. What an expansion inside the body introduces does not get it |
| `generate-identifier` | Makes an identifier with one fresh mark and no home |
| `datum->syntax` | Gives each bare symbol the scopes and the home of the context identifier |

### The rule

> **Filing.** A binder is filed under the newest scope on its identifier, with
> its name and its marks. For a definition, the ribs of splicing forms
> (`splicing-let-syntax` and the like) are left out. If no scope is left, the
> definition goes into the namespace whose code is being expanded.
>
> **Lookup.** To resolve an identifier, walk its scopes from the newest to the
> oldest. At each scope, take the binder filed there that has the identifier's
> name and exactly the marks that the identifier has up to that scope. The first
> one found is the answer. If there is none, look the bare name up in the
> identifier's home.

In words: a binder captures what was `bound-identifier=?` to it when its scope
was put on. There is no use-site scope, and no reference is ever ambiguous.

The rule rests on one invariant: *no mark is put on or taken off syntax that
already carries a rib made after that mark.* The expander keeps it because a
mark goes on at the start and the end of a step, or on an identifier just made,
and ribs are made between steps.

### An example

```scheme
(define-syntax pair-up
  (syntax-rules ()
    ((_ v) (let ((tmp 1)) (let ((v 2)) (list tmp v))))))
(pair-up tmp)                         ; (1 2)
```

Say the end of the step is 1, the rib of the outer `let` 2, and that of the
inner `let` 3. The start is gone by then. The ribs of the two bodies are left
out, since nothing is filed under them.

| Identifier | Scopes | What the rule does |
|---|---|---|
| binder `tmp`, from the template | {1, 2} | filed under 2, marks {1} |
| binder `tmp`, from the use | {2, 3} | filed under 3, no marks |
| reference `tmp`, from the template | {1, 2, 3} | at 3 the marks differ ({1} against none); at 2 they are equal, so the value is 1 |
| reference `tmp`, from the use | {2, 3} | at 3 the marks are equal, so the value is 2 |

Until [#1447] a binder captured a reference when its scopes were a subset of the
reference's. Both binders pass that test for the first reference and neither
contains the other, so Patina answered "ambiguous reference" ([#771]). In other
shapes only the wrong binder passed, and it captured silently ([#888]). Today's
expander asks the new question of the same scope sets (`ScopeSet::binds`): its
scopes are of two kinds now, and an expansion's is a mark.

### What follows from the rule

- **`bound-identifier=?`** is: same name, same marks. It decides which
  identifiers of a pattern are literals, whether a pattern variable stands there
  twice, and what a chosen ellipsis is.
- **A step marks what it returns,** not what its transformer holds. An identifier
  of a template that one call keeps has no mark yet, so in the next call it is
  the same identifier as the template's. One that came in from the use has the
  first call's start, and keeps it.
- **`free-identifier=?`** is: both resolve to the same binding, or neither
  resolves and the names are equal. An input matches a literal by it. For a
  global, the same binding means the same cell, which a renamed import shares.
- **`identifier-defined?`** is: the identifier resolves to something.
- **A top-level definition that a macro introduces is private to its step,**
  because it is filed under the step's mark. [#427] decided this for variables.
  The rule does the same for keywords, which closes [#874] and [#890]. In all
  else it is like one that the program writes: it takes effect when it runs, and
  a step that defines one name twice changes one variable.
- **The definitions of one step see each other in any order,** at top level too,
  because all that a macro expands into is filed before any of it is expanded
  further ([Libraries, programs and `eval`](#libraries-programs-and-eval)). A
  name that finds nothing even then is a reference by name to a global of its
  home, which a later form may define. Step 2 does not look into expressions. So
  if a macro introduces a name and defines it further inside, as in `(begin
  (define (get) t) (if #t (define t 1)))`, the use above the definition does not
  find it.
- **An import binds the names of the library as they are,** without marks, also
  when a macro wrote it.
- **An identifier property** is a second kind of entry: name, marks and the
  binding of the key, with the value. It is filed where a definition of the name
  would be, but no further out than the name's own binder. Its lookup walks as a
  reference does and stops at that binder. A second `define-property` for the
  same key replaces the value.
- **In a namespace** the properties are kept with the name's binding record. A
  definition of the name empties them, as in Chez, since the record itself
  stays. An export has to lead to them beside the cell, which is all it leads to
  today, and an import copies them. If a name is imported twice with two values
  for one key, and both times it is the same binding, that is an import error
  (2.5). A value that the program has given in between does not count, and the
  import replaces it.
- **A syntax parameter** is bound like any keyword. `syntax-parameterize`
  changes no scopes. It changes a map in the context of its body, from the
  parameter to its current transformer. A keyword in it that is no syntax
  parameter is a violation.
- **A local variable knows its level and the form that binds it.** The level is
  0 for run time, 1 inside a transformer, and so on. A reference from another
  level or from outside the form is a syntax error, as in Chez and Guile. The
  second happens when a transformer keeps an identifier and a later call returns
  it. Keywords have neither limit.
- **A pattern variable** counts as one in the templates of its own level that
  stand in its clause. Elsewhere in a template the name is copied like any
  other. So a macro used inside a transformer can write a template that names
  the transformer's pattern variables.
- **The procedures on identifiers need almost nothing from the running
  expansion.** The scopes and the home are in the identifier, and the binder
  table is the heap's. Only a top-level definition that has not run yet is known
  to its expansion alone ([What it holds](#what-it-holds)).

### Beside Racket and Chez

Racket and Chez part in the first six places below. The seventh was tried in Chez
only. The rule gives the draft's answer in all of them. Not listed are uses that
Chez or both simply refuse, such as a definition inside a splicing form that has
the name of the form's own keyword.

| Case | The draft | Racket | Chez | Why they differ |
|---|---|---|---|---|
| One transformer call uses two templates, one of them written in a procedure of another library; one binds `t`, the other refers to `t` | captured | not captured | captured | Racket compares whole sets, and each template has the scopes of the place it was written in |
| The transformer's own template binds `t`. The template that refers to `t` is written by a macro that is used inside the transformer | not captured | captured | not captured | A subset test lets the scope of the extra step pass |
| `#'x` under a local `x` of the same phase, such as a variable of the transformer | the local `x` | not the local `x` | the local `x` | Racket's `#'` drops local scopes. With them, two templates at different depths of one transformer would no longer meet |
| Two uses of a macro, in the body that defines it, each expand into code that stores an identifier `x` of the program. Are the two `bound-identifier=?`? | yes | no | yes | Racket's use-site scopes stay on them |
| One call keeps an identifier of its use in a variable, a later call returns it | still has the first call's start | still has it | has lost it | Chez has one start for all steps |
| A call keeps an identifier `t` of its use. A macro that the same call defines puts it under a binder `t` of its own | not captured | captured | not captured | Racket has one scope for the start and the end of a step |
| `datum->syntax` makes a `t` with the context of a generated identifier, and the template binds `t` | not captured | not tried | captured | In the draft a generated identifier has the end of a step that nobody made (3.1). In Chez it is a new name without a mark |

Other differences from Chez are no matter of the rule. A program can tell each of
them, and the draft leaves them open or is on this design's side.

- **Order.** Chez expands the parts of a call in another order, and ends the scan
  of a body at its first expression. It expands all of a library before any of it
  runs. It takes a `begin` or a splicing form that the program wrote at top level
  as a whole. And in the right side of a `define-syntax` the name still means
  what it did before.
- **Names that are defined again.** In Chez a procedure keeps to the variable
  that its name was imported for, and can still read a variable whose name has
  become a keyword. Here it looks the name up when it runs, as in Patina today.
  In the right side of its own definition an
  imported name has no value yet in Chez, and here it has the old one. And if one
  form defines a name as a variable and then as a keyword, Chez keeps the
  keyword ([Libraries, programs and `eval`](#libraries-programs-and-eval)).
- **Refusals.** Chez refuses a library or a whole program that names what nothing
  binds, also where the name is never reached, and a script too if the name is a
  generated one. It refuses a name that a library keeps to itself, if a procedure
  of the library puts it into a template and no macro of the library does. It
  refuses to define an identifier in one body that a transformer kept from
  another. And it refuses every definition in an expression.
- **Numbers, strings and the like.** Chez wraps one that stands in a form, and
  here it stays as it is ([Syntax Objects](#syntax-objects)).
- **Properties.** `define-property` inside a splicing form, for one of the form's
  own keywords, gives the property to that keyword here, and in Chez to the name
  outside.
- **A fault of Chez.** Its optimiser may answer a `free-identifier=?` between two
  constants before the definitions below are known.

So this is Chez's lookup, with a numbered start for each step in place of Chez's
one. Of today's design it keeps the ids, the interned sets and the two changes
around a step.

### Evidence

**The model** is `scripts/syntax_case/model.py` ([#1620]), some 1,600 lines of
Python that share no code with Patina. It was written from this section and
[Expansion](#expansion) alone. An earlier one, which this section reported until
2027-01-01, was never committed and is lost. The model runs `syntax-rules` in two
ways, as the native form that [stage 1 needs](#syntax-rules-stays-native) and as
a macro that writes a procedure, and the two have to agree on each program. It
has no `include`, `cond-expand`, `eval`, `load` or records, and a library in it
may import every standard name from any standard library.

`generate.py` writes random programs of ten kinds in which names meet often,
`programs.scm` holds small ones with the answer that each should get, and
`compare.py` runs both on Chez 10.4.1, chibi 0.12, Gauche 0.9.15 and Patina. It
names the reason for every difference that is known, and fails on any other. Two
errors count as the same answer, whatever they say, and a program that Chez
refuses for a known reason is not compared further. CI runs the model on all
small programs and on some random ones. It also plants 25 wrong rules, such as
Racket's comparison of sets or a library that goes form by form, and each is
noticed.

| What was run on 2027-01-01 | The model and Chez | Patina, both backends |
|---|---|---|
| 11,050 random programs with `syntax-rules` macros, 1,750 of them with a library | the same in all but three, which were given up | 5,000, 750 of them not asked of Chez and one given up: 24 differ, all invalid, since they define one name twice in a body ([#1629]) |
| 4,000 with macros that have ellipses and with the longer binding forms (`case-lambda`, `letrec*`, `let-values`, `define-values`) | the same in all but one, which was given up | 2,000, the same one given up: 11 differ, by [#1629] |
| 6,000 whose macros define several names at top level, before and after the references to them | the same in all | 2,500: 498 differ. What one macro makes is taken form by form ([#1628]) |
| 2,000 with libraries, whose procedures use macros that stand anywhere in them | the same in all | 2,000: 844 differ. A library is taken form by form ([#1628]) |
| 6,000 with bodies that define things in any order, half of them with splicing forms | the same in all | 4,000: none differ |
| 4,000 that define names again at top level, as variables and as keywords, standard names too | 1,951 the same. In 487 Chez refuses a definition in an expression. In 765 a procedure keeps to the variable that its name meant before, in 611 a form is taken whole, and in 186 it is both. All three are [above](#beside-racket-and-chez) | 2,000: 797 differ on the VM and 751 on the tree-walker. In 419 a name that has become a keyword gives the macro as a value ([#1624]), in 389 what one macro makes, or a `begin` in an expression, is taken form by form ([#1628]), and in 85 the VM calls a standard procedure that it should not ([#1631]). Some are more than one of these. With both repaired, later that day, 378 differ, the same on both backends, and all by [#1628] |
| 8,200 with procedural transformers. In 4,100 they keep identifiers in variables | the same but for 258, all explained, and two given up. 200 are refusals of Chez. In 37 its one start for all steps decides, which is the fifth case above. In 24 a transformer keeps something and sees the order of expansion, three of which are both | cannot run them |
| 237 small programs, 167 of them with `syntax-rules` alone, and 31 after the draft's examples | The model gives the draft's answer in all but one, which needs records. Chez differs in 54, where it lacks a form or refuses, or by a reason above | 167: 27 differ on the VM and 25 on the tree-walker. [What stage 1 still gains](#what-stage-1-still-gains) has all but three: two are of [#1631], and in one a macro defines a name further inside, in an expression |

No disagreement was the rule's fault. Where the model was at fault it was
repaired, and the counts are of the repaired one. Most of those faults only the
small programs found. Some were found by neither, but by reading the model
beside this text, sentence by sentence: for a global it did what Chez does and
not what is written here, it wrapped numbers and `()`, it copied data without
need, and it knew two kinds of top-level names where there is one. So there are
programs for these points now. A program that makes
more than 4,000 macro steps or 200,000 calls is given up and not compared. The
seeds are those from 30,001 on.

**Racket and Guile** are not installed where this was run, so what they answer
was not asked again. The lines below are of December 2026, from the first model
and a copy of the code at `4ce66894`. They cannot be repeated from the
repository. The references were those above with Racket 9.3 (through `eval` at its
top level) and Guile 3.0.11.

| What was run in December 2026 | Result |
|---|---|
| 62 small programs with `syntax-rules` alone, on Patina at `4ce66894` | 20 wrong on both backends, 12 of them without an error. Chez, Racket, chibi and Gauche answer all as the draft asks |
| The first model against Racket | The same in all 11,050 random programs with `syntax-rules`. In 2,000 libraries the same in all but 11, where a macro names something that its library does not bind. In 8,105 programs with procedural transformers all but 140. In 110 of these a variable is used outside its form, and Racket takes another one of that name. The other 30 are the second case of the table |
| Patina's VM at `4ce66894` against the first model | 135 of those 11,050 programs differed, and 840 of the 2,000 libraries. None of 6,000 programs whose macros define names at top level did, but those held no macro above its definition |
| Two more expanders, each written by a reviewer from this text alone | One has the context and the native `syntax-rules` that the first model lacked, and gives its answer in all 27,155 random programs of that time. The other, from an earlier version of the text, was run on real code: it expands 414 of the 422 libraries of `lib`, `test-lib` and the compat corpus. The other eight fail for other reasons, such as C code or a body without an expression |
| The programs of eleven open issues, #885's shortened and two of #887's five lines | The model answers as each issue asks |
| The copy: chibi's suite, the hygiene and control-flow matrices, `scheme_suite.rs`, Larceny's R7RS suites, and its R6RS suites on the VM | The same tallies as `main` on both backends, chibi's suite with 1226 of 1226 |
| The copy: all Rust tests | 3,339 pass and eight fail. Seven of the eight check the old rule's "ambiguous reference", one that scope ids are consecutive. The specification in Track H's property tests had to be written anew first |
| The copy: instructions, against `main` | Loading 24 libraries: 0.06% more on the VM, 1.2% on the tree-walker. A loop through a recursive macro: the same on the VM, 6% more on the tree-walker, which resolves names at run time |
| The copy: the 11,050 random programs | It differs from Chez in 5, all of them invalid: they define one name twice in a body |

The copy was today's expander with the lookup rule, one mark for each step, and a
parameter that a macro introduces emitted with its `lambda`'s scope. One mark is
enough there, because a `syntax-rules` macro cannot keep an identifier. That
change has landed since ([#1447]).

Not tried then: the new expander itself, `ExpansionContext`, and the GC lanes.
The expander stands since 2027-01-01, and [What stage 1 still
gains](#what-stage-1-still-gains) has what was run on it.

### Limits

- **A transformer that expands code itself,** with `eval`, can get hold of
  identifiers whose binding forms have ended. If one of them comes back in the
  result, the invariant can fail for it. Its binder is then not found, and the
  name is looked up further out. The draft does not say what such an identifier
  means.
- **The model is not a proof.** See [Deferred
  Mechanization](#deferred-mechanization-at-the-syntax-case-boundary-h5).

## Syntax Objects

A syntax object is a pair or vector of syntax objects, a datum that is neither
symbol, pair nor vector, or a *wrapped* object. A wrapped object is a heap
object of its own type. It generalises today's identifier object.

| Field | What it is |
|---|---|
| `datum` | A symbol, a pair, a vector or another datum. Its parts may be raw or wrapped |
| `scopes` | The id of a set in the heap's table of scope sets. The reader's identifiers have *none*, which is not the empty set: they count as raw symbols |
| `home` | The namespace, by a reference to its heap object. Each namespace has one today, its *mutable specifier*, which is made when somebody first asks for it. An identifier that `generate-identifier` made has no home. In what a transformer returned raw, this says *bare* |
| `pending` | Changes still to be made to wrapped parts inside `datum`. This is a scope set's id too: "add these ribs, and put these marks on". Where a start is already there, putting its end on takes it off |
| `source` | The location, an id in the table of documents |

The object has 32 bytes, as today's identifier has, for a list as for a name: the
three ids fit in one word and what its header has left. Nothing here needs
`Drop`, no reference is written after the object is made, and marking reports
the ids to their tables. That is what `PRD/GC_PRD.md` §6 asks of syntax objects.

**Every change costs the same, whatever the size of the form.** To wrap, to put
a mark on or to add a rib makes one new object: the change goes into `scopes`
and is noted in `pending`. The parts are changed when somebody looks at them:

- a raw symbol, pair or vector takes the parent's `scopes`, `home` and
  `pending`;
- a wrapped part keeps its own `scopes` and `home`, and gets the parent's
  `pending` applied;
- anything else stays as it is.

A start and its end cancel in `pending` as they do in `scopes`. Today both
changes around a step copy the whole form, and that copying is most of [#667],
where a `cond` of 3,000 clauses took 42 seconds in October 2026 and takes up to
13 on 2027-01-01. This is decision 16 of the GC plan, "lazy scope propagation".
The plan has it as a project beside the GC stages. Here it is part of stage 1
and waits for them, and #667 waits with it.

**Sets must stay cheap in deep code.** #667 asks for code nested thousands of
levels deep, where every level adds a rib. A sorted array for each set would be
quadratic again. So a set is stored as its newest scope and the id of the rest,
and beside them the id of its marks alone. Adding the newest scope is then one
lookup in the table, and "the same marks" is a comparison of two ids. Taking a
start off costs as little, because it is the newest scope at that moment. A
binder is looked up by its name first, so a name that nothing local binds needs
no walk.

**Three things are new for the collector.**

- An entry of the table of sets names two others, the rest and the marks, where
  one of today's scope-set table names none. Marking follows them, in a loop, because the chain
  is as long as the code is deep.
- An entry of the binder table names a set of marks. That keeps the set and its
  number, but it does not count as a use of the marks. Otherwise a definition
  that a macro introduced would keep itself.
- The sweep of the document tables gives the entries it keeps new numbers and
  corrects them in identifiers only. It has to correct them in every wrapped
  object.

**What a transformer returns** may be raw lists with wrapped parts. The expander
wraps it with no scopes, the home *bare* and the pending end of the step. A raw
symbol that would take that home is an error, in `quote` too, as in Chez and
Guile. (The draft calls it no syntax and does not say what happens.) It stays
one if it becomes an argument of another macro first. The result is opened one
layer at a time, so a circular one does no harm until something needs all of it.
`quote` and `syntax->datum` do. They remember the pairs and vectors they have
copied, and build the cycle again. What holds no syntax object is not copied: it
comes back as the same object, as today.

**Program text stays raw.** The reader makes what it makes today: pairs, and
identifiers with a location. Their `scopes` is *none*, where it is the empty set
today, so they count as raw symbols. The expander keeps scopes and home beside
the form, in the *context*. It wraps a part only when the part leaves its
context: an argument of a `syntax-rules` use, or a form that is handed to a
procedural transformer.

## Expansion

### The context

The expander walks a form together with its context. That is:

- the scopes, home and pending changes that a raw part of the form would get;
- the scopes and home of program text at this place, for the forms of a file
  that a macro includes;
- the map of syntax parameters, the level, and whether a definition may stand
  here;
- the place of the macro use and the chain of expansions, for error messages.
  Today they are stamped on every identifier of a result. Here nothing is
  copied, so they wait in the context until a part is wrapped.

A binding form adds its rib to both sets of scopes in the context of its body,
and leaves the body alone.

A `syntax-rules` step gives the skeleton of its template, raw, in the context in
which the template was written: its home and its scopes with the step's end
added, and that end as the only pending change. Each argument is wrapped in the
context of the use, with the step's start put on. The pending end takes the
start off again, so an argument leaves as it came. If the rules came as an
argument of another macro, that context is the argument's own and not the
definition's. The level, the map of syntax parameters, whether a definition may
stand here, and what program text would get stay those of the use. What was
pending where the macro was defined is applied to the wrapped parts of its
template when the macro is made. Later it would reach the arguments as well. So
the cost of a step depends on the template and on the number of arguments, and
not on their size.

### A body

1. Put a fresh rib on the body's context.
2. Take the forms from left to right. Expand each until its head is a core form.
   - `begin`: its parts take its place. An empty one counts as an expression
     whose value is unspecified, as today.
   - A splicing form: file its keywords under a rib of its own and evaluate
     their right sides at once, for `splicing-let-syntax` outside that rib, for
     `splicing-letrec-syntax` inside it. Then its parts take its place. One
     without parts counts as an empty `begin`, as today.
   - `define`: file the name. Keep the right side, with its context.
   - `define-syntax`, `define-syntax-parameter`, `define-property`: file the
     name and evaluate the right side at once.
   - Anything else is an expression. Keep it, with its context. Definitions may
     still follow.
3. Expand what was kept, in order and from the head on, since the body may have
   made that head a keyword by now. If the last form is not an expression, the
   value of the body is unspecified. A body with no form at all is an error, as
   today.

So a procedure can use a macro that the body defines further down:

```scheme
(define-syntax k (syntax-rules () ((_) 'outer)))
(let ()
  (define (f) (k))
  (define-syntax k (syntax-rules () ((_) 'inner)))
  (f))                                ; inner
```

Chez, Racket, Guile, chibi and Gauche answer `inner`, and Patina does since
2026-12-29, when its desugarer took over this order ([#889], [#1515]). Until then
it answered `outer`, on both backends and without an error.

### Libraries, programs and `eval`

**A library is one body, without the rib of step 1.** Its definitions go into
the library's namespace, where its exports are looked up. One that a macro
introduced is filed under the macro's mark, as at top level. Step 2 runs over
all forms. Step 3 then goes form by form: expand, compile, run, let go of the
code. So a procedure can use a macro that its library defines further down, as
in Chez, Racket and Guile. Today it cannot, as in chibi and Gauche. A library
may define a name that it also imports, as today and as five bundled libraries
do. Its own definition then holds for the whole library, but takes effect only
when it runs. A form that runs earlier finds the imported value, as today. If
the imported name is a keyword it has no value, and such a form gets an error. A
definition in an expression is refused, as in a body ([decision
12](#decisions-for-the-owner)).

Between two forms the library's own code runs, and the load may collect, as
today. The forms that wait are in the library's
[context object](#expansioncontext), each with its own context. As long as no
transformer is a procedure there is no such object, and each form waits behind a
handle, which roots it (`docs/GC_DESIGN.md` §9.11). The load may also collect
between two forms that step 2 reads, or the garbage of all macro steps would add
up. One thing is lost: a datum that two definitions of one macro use quote is
copied for each of them, so `eq?` tells the copies apart, as in Gauche. A load should
need little more memory than today: the parsed forms are held whole today too,
and what is new is that definitions which macros produce wait in expanded form.

**A library's transformers may not use its own variables.** When a macro is used
at the top level of its library, none of the library's procedures has run yet.
Inside a later form, or in an importer, they have. So such a call would work or
fail by the place of the use. The expander refuses it everywhere: if a
transformer's expression names a variable of the library that is being expanded,
be it defined above or below, by itself or by a macro, that is an error, and it
says that the procedure belongs in a library of its own. An imported name counts
too if the library defines its own further down. The draft leaves the case
undefined, and Chez and Racket refuse it ([decision
9](#decisions-for-the-owner)).

**A program goes form by form,** as today, and so does the REPL: a form is
expanded, compiled and run before the next is looked at. A transformer can call
a procedure that an earlier form defined.

- **What a macro expands into** is taken like a library: step 2 runs over all of
  it, without a rib, and step 3 follows. So the procedures and keywords that one
  expansion defines can use each other in any order, and the macro means the
  same at top level as in a body. For procedures this is so today
  (`settle_early_bindings` in the desugarer).
- **A `begin` or a splicing form that the program wrote** is expanded part by
  part, each to its end. A keyword that one part defines holds for the parts
  after it. For `begin` that is R7RS's rule: its parts count as if the `begin`
  were not there.
- **Then all of the form runs.** So an import in it loads before any part runs,
  which is the order that [#826] asks to keep, and a transformer cannot call a
  procedure that the same form defines.
- **A top-level `define` takes effect when it runs.** For the expander the name
  is the new variable from the start of the form, so a right side can refer to
  itself even if the name was a keyword. But the variable keeps the old value
  until then, so that `(define car (let ((old car)) …))` works, as today and in
  Guile. If the form fails before that, the name keeps its old meaning.
- **A definition inside an expression** is accepted here, as today, and a
  keyword too. A `begin` there is taken whole, whoever wrote it: step 2 runs over
  its parts, and step 3 follows. So the clauses of `when` and `cond` behave
  alike. A splicing form there has a body of its own, and an `import` is an
  error, both as today. What follows a definition in the same form takes the name
  for the new one, also if the definition never runs, as in `(if #f (define k 1)
  (k))`.
- **A keyword takes effect at once,** and stays if the form fails later, as
  today. So if one form defines a name as a variable and then as a keyword, the
  variable is what stays, as today and in Gauche.

**`eval` and `load`** work like a program. If the environment is immutable, the
expander refuses a definition itself, before it binds anything. Today's does so
too, since [#855], but in an expansion of its own, whose result is dropped: the
form is expanded twice.

### Levels

A transformer expression is expanded one level up, in the same namespace and
with the same imports. There is no second copy of a library for expansion. A
reference to a local variable of another level is an error at expansion. A
global variable is looked up when the transformer runs, except that a library's
transformer may not use one of its own library, as said above. If the variable
has no value yet, the error says that the form being expanded defines it.

### Macro uses

A use is a list, proper or not, whose head is a keyword, a keyword by itself, or
a `set!` of a keyword. The transformer gets the whole form. Only a transformer
from `make-variable-transformer` gets `set!` forms. For any other keyword they
are a violation.

A keyword is recognised by its binding and never by its spelling. That holds for
`syntax-rules` ([#1295]), for `unquote` and its companions ([#778], [decision
13](#decisions-for-the-owner)), and for `...` and `_` in patterns and
templates. There are two exceptions. An ellipsis that the program chooses is
every identifier that is `bound-identifier=?` to the one given (4.5, 5). And the
words inside `cond-expand` and inside import sets, as `library`, `not` or
`only`, are no keywords. They are read by name, as today.

The environments of R5RS then need the auxiliary keywords that they lack today:
`else`, `=>`, `...` and `_` in `null-environment` and `scheme-report-environment`.
(`unquote` and `unquote-splicing` are there since [#778], and in `(scheme r5rs)`.)

### `syntax-rules` stays native

Every program loads `(scheme base)`, whose derived forms are `syntax-rules`
macros. So a `syntax-rules` form that is itself the right side of a definition,
or of a binding in `let-syntax` and its like or in `syntax-parameterize`, stays
a compiled object which the expander applies directly. It never stops the
expander. Its pattern variables need no rib: an identifier of the template is
one if it is `bound-identifier=?` to one of the pattern. Anywhere else,
`syntax-rules` evaluates to a procedure, as the draft asks.

## `ExpansionContext`

### Why the expander has to stop

A transformer is a procedure of the program. Three rules forbid calling it from
inside a running Rust expander:

- A procedure that calls back into the program is Scheme, or a frame of the
  machine (`AGENTS.md`). Otherwise a continuation captured in it cannot be
  resumed.
- Nothing is collected while Rust code holds a context `Cx` (`PRD/GC_PRD.md`
  §11.3). A transformer may run for long and allocate much.
- A `Value<'gc>` in a Rust variable does not survive a collection.

So the expander is a built-in that *stops* when it needs the machine and is
resumed with the answer, as `eval` and `environment` are today. It keeps a stack
of frames of its own, instead of recursing in Rust, so that nothing of it is on
the native stack while it waits.

```
form ──► expand ───────────────────► resolved code ──► compile ──► run
           ▲  │ stops
    answer │  ▼
         the machine
```

| Stop | When | What the machine does | Answer |
|---|---|---|---|
| call | a use of a macro whose transformer is a procedure | calls it | what it returned |
| run | the right side of `define-syntax`, `define-property` and their like | compiles the expanded expression and runs it | its value |
| load | an `import` in the middle of a form | loads the library, if that has not been done, and binds its names as a bare `import` does | nothing, or what left the load: an error, or on the tree-walker an escape. Both go on unchanged |
| pause | between any two steps of the expander, once the heap wants a collection or the program is interrupted | passes a safe point | nothing |

**A pause can come anywhere,** in the middle of one large expression too,
because the stack is the expander's own. Today a `cond` of 300 clauses with `=>`
allocates 175 MiB before anything can be collected, and an interrupt waits until
the form is expanded. With each answer the machine says whether it may collect
here. If it may not, only an interrupt is a reason to pause, because the heap's
wish stays posted and the expander would stop at every step.

**Today's limit of 10,000 forms stays.** A macro that expands into itself still
has to end with an error, so the frames, and the macro steps taken in one place,
count together against the limit. A form that contains itself stays an error
too.

**The finished form is not a stop.** As its last step the built-in hands over
the code, and the machine runs it in place of the built-in's frame. So a
continuation captured while the form runs can be entered again after the form
has ended, as today with `eval`. In a library the context stays, because later
forms wait in it. The library's registry entry holds it, as it holds the forms
today.

**New in the machine** are *run*, *pause* and this last step. *Call* and *load*
exist, as `BuiltinStep::Call` and `LoadLibrary`, but a built-in can be resumed
only after a load today, so the registry of primitives learns the rest. And
*load* learns to bind the names. The expander cannot do that, because the VM has
to note where a name that meant a primitive gets a new meaning.
`BuiltinStep::Collect`, by which `(gc)` collects, will not do for a pause: it
always asks for a full collection, where a safe point does what is due and
raises an interrupt. The public `Step` keeps its four cases, as ruled (Q2 on
[#782]).

A program without procedural transformers stops only for an import in the middle
of a form and for a pause. Until its first stop the context of a form is a plain
Rust value, and no object is made. A library always has the object, because its
forms wait while its own code runs. (Until stage 3 handles do for them.)

### What it holds

| Part | Notes |
|---|---|
| Frames | Where the walk stands: the form, its context, and what has been built of it |
| Values | A stack of slots that core owns. A frame holds an index into it, because `patina-frontend` has no unsafe code and may not keep a raw value. The transformers in a map of syntax parameters are here too |
| Scope sets | Those of every context that a frame or a waiting form has. They are reported to the collector as carried. Program text is raw, so while a body is open nothing else may carry its rib, and without the report a collection would drop the body's binders |
| Namespaces | The one the form is expanded in, and the homes that frames and built code name. An `Rc` keeps a namespace's table, but not its records and cells |
| Literals and links | One pool for each piece of code being built: the form's, and one for each right side that is expanded inside it. The pools are traced from here and are not registered as roots. A literal can lead to a continuation that holds the context, and under a root neither would ever go. When a piece of code is finished, its pool is registered as a root, as today's are from the start, until the machine traces the code itself |
| Top-level definitions that have not run | Each with its name, the properties that it has been given, and its cell, which is a new one unless the name is a variable of this namespace already. The namespace knows nothing of all this yet, because a transformer, or a library that is loaded meanwhile, must still find the old value. `Declarations` in the desugarer keeps them apart in the same way. That the cells are not traced is sound today only because nothing is collected during expansion (`docs/GC_DESIGN.md`, on `BindingLocation::Cell`). They are traced from here. When the definition runs, the name's record is pointed at the cell and takes the properties. (`define` makes the new cell only then today. Here it has to exist before, since it may be the key of a property) |
| Memos | Thrown away if a collection has run since they were filled, except one: the copies of quoted data, by which two quotes of one datum give one object. A program would see that loss with `eq?`, so these pairs are traced from here, and only the index over them is made again |
| The stop under way | Its *ticket*, which is a number. For a call also the start of the step, and the name and place of the use, as a `SourceLocation` and not as an id |

`identifier-defined?`, `free-identifier=?` and `identifier-property` have to see
those definitions too, when a transformer calls them. So the machine knows whose
transformer is running. It keeps that context as part of its dynamic state, as
it keeps the current handlers (`docs/VM_RUNTIME.md` §5.6). Every jump out of the
call, or back into it, then restores the right one. What an expansion had found
when it was left is forgotten, and nobody has to clean up.

Binders are not in this list. The binder table is the heap's. An entry lives as
long as something live carries its scope, as introduced definitions do since GC
5c.9. If a form called no transformer and left neither a macro nor a syntax
object behind, its ribs' entries can go when the form is done.

### Where it waits

The context is a **heap object that owns a Rust structure**, a host payload as a
tree-walker closure or a macro is today. While the expander is stopped, the
suspended built-in's `state` is a pair of this object and the ticket of the
stop. On the VM it is in the register of the stop's stub frame (`resume_stub`,
`load_stub`, or the pause's own), on the tree-walker in a `ResumePrimitive`
continuation. That is the first entry in §11.3's list of what may hold values
across a collection.

- **Leaving.** A transformer may raise an error past the expansion or call an
  outside continuation. The frame goes, and nobody has to clean up. The context
  is garbage, unless the program has kept a continuation of the transformer.
  What the form had done by then stays, as today: keywords it defined and names
  it imported are in the namespace. A definition that has not run leaves nothing
  behind.
- **Coming back.** The draft leaves it undefined to return into a transformer
  call a second time. When the built-in is resumed, it compares the ticket in
  its `state` with the one the context waits for. If they differ, it answers an
  error that the program can catch, on both backends. (`DeadReturn` does this
  for callbacks on the VM alone. The tree-walker drops such a return in
  silence.) Entering a call again before its first return works.
- **Coming back into a library.** The loader that would finish the library is a
  Rust function, and it is gone once the load has ended or has been left. So it
  closes the library's context on its way out, and a closed context refuses
  every answer with that same error. Today a continuation of a library's body
  that is entered after the load does not resume the built-in at all. What it
  should do is an open question of the owner ([#779], part 2). The issue
  proposes that the rest of the library's body runs, as in chibi and Gauche.
  This design does not stand in the way of that, because the forms that wait are
  in the context.
- **Nesting.** A transformer may call `eval`, or import a library that has
  transformers. Each expansion has its own context in its own frame.

### Who runs it

The same built-in serves every place that expands a form. Only the loop beneath
its frame differs.

| Whose form | The loop | Collects while a transformer runs: VM | Tree-walker |
|---|---|---|---|
| A program's, the REPL's, a host's `eval_*` | the outermost | yes | yes |
| A library's that one of these imports by a bare `import` | the loader's | yes | yes |
| A library's, loaded by a running program or by an import inside a form | the load's, with the driver of the loop that asked for it ([#948]) | if that loop has one | no |
| `eval` and `load` in a running program | the loop that runs the program | as that loop does | as that loop does |
| A host primitive's `eval_expr` | a nested loop without a driver | no | no |

The tree-walker takes the same stops at the top of its trampoline, where it
takes `Step::Call` today. A load at a call stays deferred there for good, as
ruled on 2026-12-01.

`--dump` and `(vm-compile …)` expand a form and never run it. They will have to
run right sides and transformers, and still not the form.

### What it asks of the GC plan

- **Decision 17** proposed "an `ExpansionContext` root provider". It was decided
  on 2026-12-27 as this design has it: an object that a suspended operation
  holds. A provider would have to be unregistered on every way out. And a
  continuation captured in a transformer can be reached from the context and
  holds the frame that owns it, which under a root is a leak and under a traced
  object is a cycle that gets collected. The literal pool and the memos that
  decision 17 names stay, as the table above has them ([decision
  2](#decisions-for-the-owner)).
- **A place among the host payloads.** Core's table of them is a closed enum,
  and by the ruling T2-4 on [#1052] it stays one until FFI needs a `dyn` arm.
  The context is a structure of `patina-frontend`, which core cannot name. So
  core gets an arm with what the collector must see (values, pools, scope sets,
  namespaces). The expander's own part lies in it as a box that core cannot look
  into and only drops. It holds no heap word, and no number of a table entry
  that a collection can free or renumber. The other way is to add the `dyn` arm
  earlier.
- **Point C ends on the VM** ([#826]). An import in the middle of a form, or in
  what `eval` and `load` evaluate, is a *load* like any other, and on the VM a
  load collects. On the tree-walker the window stays, and is written down as a
  limit. The rulings of 2026-11-28 and 2026-12-01 stay: a nested loop collects
  only if a stub frame's own load instruction started it, and on the tree-walker
  none does. [References](#references) lists what says today that point C is
  deferred for good.
- **The table of objects in §6** gets the word `home` in the identifier's row,
  which is a value and is traced, and a new row for wrapped lists and vectors,
  of 48 bytes. Decision 16, lazy scope propagation, becomes part of stage 1
  here.
- **A write to an old object,** once the heap is generational. The context
  changes only while the expander runs, and nothing collects then. So one
  `HostPayloadTable::store` at each stop covers it, and one when a library hands
  over a finished form, since its context lives on while that form runs.
- **Rules in force that apply here.** The context and the object behind *home*
  hold environments, so `queue_dead` and `last_holder_namespaces` weigh both
  (ruling 6 (iv) on [#782]). The bytes of the context and of the binder table
  count as external bytes (M3), and the context changes its size at each stop,
  while a payload is charged once today. The binder table is behind a
  `HeapTable`, and its names are Rust strings, because the heap's symbols are
  weak (ruling 8). The key of an identifier property is a binding. For a global
  that is the word of its cell, which all importers share, so whoever keeps the
  key keeps the cell alive (rulings of 2026-11-03).

### Other ways

| Way | Why not |
|---|---|
| Call transformers from Rust, on a nested loop | The smallest change, and what the earlier plan had. But a continuation captured in a transformer cannot be resumed, and a transformer that allocates runs without a collector, bounded only by the memory budget. It is the way back if the explicit stack proves too slow. That would give up point 4 of the summary, so the owner would decide again |
| A native stack for each expansion | The collector cannot read the raw words on it |
| An expander written in Scheme, as Chez, Racket and Guile have | It can stop anywhere for free. But every start would have to load it, 10,558 lines in Chez and 3,196 in Guile, and it needs an expanded copy of itself to be built. Guile's, the portable *psyntax*, comes with one. Not measured |

## Resolve Once, Before the Backends

*(Recorded on 2026-08-31 as a decision that this rewrite must make. Answered on
2026-12-25.)*

**The answer is yes, and it is part of the new expander.** The expander expands
**and resolves** in one place, and both backends get code in which every name is
resolved.

Hygiene is spread over the pipeline today. The desugarer stamps scopes and keeps
an environment of its own. The VM resolves names at compile time
(`alpha_rename`), the tree-walker at every read, and the CPS transform carries
scopes for it. Every defect in triage families 33–39 was an interaction between
two of these, while chibi's suite read 1226 of 1226 on both backends, because
both share the desugarer.

Each reference is resolved twice. The desugarer does it to refuse syntax used as
a value. It keeps the answer, as a link, only for what a library's macro refers
to ([#438], [#837]), and throws every other answer away. Until [#1447] the two
could disagree: for a parameter that a macro introduced, the desugarer counted
the `lambda`'s scope, and the backends did not.

```scheme
(define-syntax sum-from
  (syntax-rules ()
    ((_ n) (let ((i 100))
             (define-syntax base (syntax-rules () ((_) i)))
             (let loop ((i 0) (acc 0))
               (if (= i n) acc (loop (+ i 1) (+ acc (base)))))))))
(sum-from 3)                          ; 300
```

Chez, Racket, Guile and chibi answer 300, and so does Patina since. Before, it
answered 3 on both backends, as Gauche does.

**What the expander hands over.** A local variable gets an identity beside its
spelling. The names that are generated today, such as `x__#0` and `a_4`, are
ordinary names, and a program that uses one of them reads the wrong variable. A
global carries its name and its home. As today, the VM links it to its binding
record when the code is linked, and the tree-walker looks it up when it runs. If
the name has become a keyword by then, that is an error, for an assignment too,
as it is in Patina since 2027-01-01 ([#1624]). Before, the program got the macro
object, and an assignment made the name a variable again. Only
a definition that a macro introduced carries the record itself, since no name
leads to it. Error messages keep the spelling.

What the decision had to settle first, by its old numbers:

1. **Runtime code creation.** No obstacle. `eval`, `load` and the REPL already
   expand each form when it arrives. A reference to a global that does not exist
   yet stays a reference by name to its home, so a later definition is found.
2. **Definition-environment relinking.** *Home* replaces it. An identifier says
   itself which namespace to ask, wherever a transformer puts it. Relinking
   cannot serve transformers: it works from the list of identifiers in a
   `syntax-rules` template, and its table lives for one form. [Scoped Relinking,
   Sized](#scoped-relinking-sized) keeps the measurements of 2026-09.
3. **Cross-backend contract.** Resolved code becomes the interface.
   `hygiene_matrix.rs` and Track H's harnesses H1 and H3 hold the answers. H2,
   which checks the lookup rule itself, and the tests that expected an
   "ambiguous reference" were written anew with [#1447]. Those that read the
   scope trace expect the lines of each expander, and those about the relinking
   records go with today's.

**Why not in today's code.** Stamping every identifier with all its scopes under
today's backends would be wrong and slow. The backends bind an introduced
parameter at fewer scopes than its references carry, and on the tree-walker
ordinary loops took 17 to 21% more instructions in a trial, up to 45% at 16
nested scopes. The new expander does not take that road: scopes end in the
expander, and resolved code has none.

**What goes afterwards.** The lookups in `alpha_rename.rs` (about 700 lines),
the scoped tables, views and fallbacks in `environment.rs` (about 1,100, some
300 of them for the tree-walker alone), `scope_resolve.rs` and `scope_index.rs`
(about 850 with their tests), the scopes in the CPS transform, and relinking.
What was left of Track Q's consolidation queue (Q7) becomes the removal of code
that nothing reads.

**What a host loses.** The tree-walker can evaluate a form in a frame that the
host built, because it looks names up there when the form runs. Resolved code
has no such lookup, so the tree-walker will refuse it, as the VM has since
[#853] ([decision 15](#decisions-for-the-owner)).

## Forms and Libraries

| Form | How it is made |
|---|---|
| `syntax-case`, `syntax`, `quasisyntax`, `quote-syntax` | Core forms, over today's pattern matcher and template engine. A clause becomes a call that matches a compiled pattern, then the fender and the output as ordinary code, so no Rust frame is beneath them. A pattern variable is a third kind of local binding, next to variables and keywords |
| `with-syntax`, `identifier-syntax`, `erroneous-syntax` | Macros in Scheme. The draft prints the first two. Its `with-syntax` lacks the clause for `custom-ellipsis` that its own syntax has (4.4), and its `identifier-syntax` has a wrong bracket |
| `custom-ellipsis` | Recognised by its binding, in all four forms that take it |
| `define-syntax-parameter`, `syntax-parameterize`, `define-property` | Core forms |
| `make-variable-transformer` | Makes a record of its own type, which the expander knows |
| The procedures on identifiers and syntax objects | Primitives over the binder table |
| `er-macro-transformer`, `ir-macro-transformer`, `lisp-transformer` | Scheme, from the draft's appendix, last |

**Musts that are easy to miss.**

- A pattern variable cannot be assigned (4.1).
- `syntax-case` signals a violation if no clause matches, and its output
  expression is in tail position (4.2).
- `quasisyntax` has levels, like `quasiquote`. `unsyntax` with no operand or
  with several, and all splicing, stand only inside a list or vector. Pattern
  variables and ellipses work in all that is not unquoted (4.3).
- `generate-identifier` without a symbol, and `generate-temporaries`, give names
  that no identifier has yet. The second takes a wrapped list too (3.1).
- `unwrap-syntax` opens one layer, and returns an identifier or an unwrapped
  object as it is. `quote-syntax` leaves pattern variables alone (3.2).
- A right side of `define-syntax` whose value is no transformer is an error
  (2.2).

### Repairs of the pattern and template engine

Today's engine breaks a rule of 4.2, 4.3 and 5, and the new forms would inherit
that. The engine stays, so it can be repaired at any time, and at the latest
before stage 4: variables of different depth in one template, by [decision
5](#decisions-for-the-owner).

The other rules hold. Since 2027-01-01 an ellipsis has to follow a pattern, and
the pattern of a rule has to begin with an identifier, [#1627]. An ellipsis
behind the keyword, as in `(_ ... x)`, is refused too, as in chibi and Gauche.
Chez and the draft's own definition of `syntax-rules` take it. [#1388] did these
on 2026-12-31: any number of
ellipses after a subtemplate; an error for a template with more of them than
each of its variables has, and for lengths that differ under `... ...`; one
ellipsis at most in a vector or dotted pattern; a dotted list inside `(... …)`
in a `quote`; and more than 255 pattern variables.

### Reader and libraries

**Reader.** `#'x`, `` #`x ``, `#,x` and `#,@x` read as lists headed by `syntax`,
`quasisyntax`, `unsyntax` and `unsyntax-splicing`. All four are errors today.

**Libraries** ([decision 3](#decisions-for-the-owner)).

- `(r7rs-drafts macro-fascicle)`, with everything. The draft calls it temporary
  and wants it gone once R7RS-large is ratified, so nothing in `lib/` may import
  it. What `lib/` needs comes from an internal library.
- `(rnrs syntax-case)`. All its names but `syntax-violation` are in the draft.
  The placeholder for `identifier-syntax` in `(r6rs base)`, which `(rnrs base)`
  exports again, is replaced by the real one, and `lib/r6rs/PROVENANCE.md` says
  so. An import written `(for (rnrs base) expand run)` is accepted under
  `--allow-r6rs`, like R6RS's other syntax.
- SRFIs 139 (syntax parameters) and 213 (identifier properties), and of SRFI 211
  (Scheme macro libraries) the parts that the draft covers. In SRFI 213 a
  transformer does not call `identifier-property`. It returns
  `(capture-lookup proc)`, and the expander then calls `proc` with a lookup
  procedure, which is one more *call*. SRFI 188 is there already.
- `syntax-rules`, `let-syntax` and `letrec-syntax` stay the bindings of
  `(scheme base)`, in every R7RS library that exports them. `(r6rs base)` and
  `(rnrs base)` keep SRFI 188's splicing forms under the last two names, as R6RS
  has them ([#424]).

### Violations and positions

**Violations.** Today a syntax error is a Rust value that holds text, and a
handler sees no irritants. Until 2027-01-01 its kind was even guessed from that
text: a wrong use of a macro called `parse-it` answered `#t` to `read-error?`
([#1626]). Now whoever read the text or opened the file says it. A
violation becomes an error object that keeps the form and the subform, each `#f`
where nothing useful is known. `syntax-error` keeps its message and its irritants apart, the
irritants as syntax objects, and takes only a string as message. A program reads
them with `error-object-message` and `error-object-irritants`. R6RS's
`syntax-violation?` and its accessors belong to `(rnrs conditions)`, which
Patina lacks, and the report's own fascicle on errors is not out yet.

The object is made before the error leaves the machine, because an error that
crosses to the host may hold no heap value. Its kind should follow
`&heap-exhausted`, which GC stage 5 made an error object with a predicate of its
own, and with irritants that say what the heap is like ([#1057], [#1059]).

**Source positions.** A syntax object carries its location. A form that a macro
introduces gets the place of the use, and an identifier of the template keeps
its place in the template, as today. Error messages with a caret and the chain
of expansions keep working. The draft has no procedure that returns a location
([decision 10](#decisions-for-the-owner)).

## Order of Work

| Stage | What | Done when |
|---|---|---|
| **1. The new expander,** for today's language only | Beside the old one, behind a test switch: marks and ribs, the binder table, *home*, the syntax object, bodies and libraries from left to right, the explicit stack with *load* and *pause*, resolved output | Both expanders agree, but for the changes listed under [Backward Compatibility](#backward-compatibility). Then the new one is the default. [More](#stage-1-in-detail) |
| **2. Clearing out** | The old expander, relinking and the backends' lookups by scope are deleted | They are gone. No lane gives another answer, and the tests that looked inside the old way are replaced. A [record of the old expander](#a-record-of-the-old-expander) was written first |
| **3. Transformers are procedures** | The library `(r7rs-drafts macro-fascicle)`, which grows with each stage. Syntax objects as values, `quote-syntax`, `#'` and `syntax` without pattern variables, the procedures on identifiers, *call* and *run*, violations as error objects | Chapters 2.1, 2.2, 2.7 and 3 of the draft, and 2.6 without syntax parameters and properties |
| **4. `syntax-case`** | With the rest of `syntax`, `quasisyntax`, `with-syntax`, `custom-ellipsis`, `identifier-syntax`, `erroneous-syntax` and variable transformers | Chapters 2.4, 4 and 5 |
| **5. Parameters, properties, libraries** | Syntax parameters, identifier properties, and the other libraries of [Forms and Libraries](#forms-and-libraries) | Chapters 2.3, 2.5 and the rest of 2.6, and every example of the draft but the appendix's |
| **6. The appendix** | Explicit and implicit renaming | The appendix's examples |

Stage 1 is most of the work. It adds no form. When this was written it was worth
doing alone for the issues it closes. Most of these are closed now, so its main
reason is that stage 3 cannot do without it, and beside that the time that macros
take in deep code ([What stage 1 still gains](#what-stage-1-still-gains)). For
scale: today's desugarer and macro expander are about 12,000 lines without their
tests, Chez's `syntax.ss` is 10,558, and Racket's `expand/` and `syntax/` are
13,700. No time is estimated here.

### Stage 1 in detail

- **Read** from [Hygiene Model](#hygiene-model) to [Resolve
  Once](#resolve-once-before-the-backends).
- **Needed first:** a place among core's host payloads, and both backends taking
  resolved code beside today's.
- **The comparison.** Every suite and the compat corpus runs with each expander.
  On the VM the bytecode of every form is compared, where a local is a register
  and a global a binding: `scripts/syntax_case/walk.py code`, in CI. Two things
  had to go from the VM's compiler first, or programs that both expanders get
  right gave different code. It sorted the variables that a closure captures by
  their generated names, and now has them in the order of their first use. And it
  never used a primitive's instruction for a relinked name, where the new
  expander has no relinked names; now it does. The tree-walker resolves today's
  code only when it runs, so there the answers are compared. `--dump` refuses a
  program with an import, so the VM writes what it loads to a file instead
  (`PATINA_CODE_LOG`), with the libraries.
- **Each changed answer is a pull request of its own,** with its tests and its
  rows in `DIVERGENCES.tsv`: in today's expander where that is cheap, otherwise
  behind the switch. So turning the switch changes nothing that was not decided
  before.
- **Done** also means that the programs of [#667] pass both points of that
  issue, that the small programs with `syntax-rules` alone give the answers
  written in `programs.scm`, that the random programs differ from the model
  nowhere, that each issue below has a test, and that no library takes more
  instructions to load.
- **Carried over:** quasiquote and its lowering, the library parser with
  `cond-expand`, `include` and exports, `--dump` and `(vm-compile …)`,
  `macro-debug-mode`, `PATINA_SCOPE_TRACE`, and what lanes pin: the calls into
  the expander in `reentry_lint_control.rs`, the `Trace` derive of the context,
  the Miri subset. `PATINA_AMBIGUITY_LOG` went with [#1447].
- **Documents that change with stages 1 and 2:** `AGENTS.md` (the line on
  `patina-macros`, and the rules on fast paths, walks of code and traced scope
  sets), `docs/MACRO_SYSTEM.md`, `docs/VM_COMPILER.md` §5,
  `docs/VM_DECISIONS.md` §10, `docs/GC_DESIGN.md` §9.10, and `docs/README.md`
  for `CoreExpr`.

### A record of the old expander

The owner asked for it on 2026-12-27: today's expander has an elegance that is
worth keeping on paper. It is written at the start of stage 2, before anything
is deleted, because then both expanders run and each claim can be tried on both.
It goes into `PRD/ARCHIVE/`, and names the last commit that has the old code.

It says how the old way works, with one program followed from the reader to the
code of each backend, and why it was built so. For each idea it gives what the
idea made easy, where it stopped being enough, with the issue that showed it, and
what became of it. The ideas are at least these:

- one operation, the flip, that both marks what a macro introduces and leaves
  alone what the use passed in, with no renaming;
- hygiene as plain data: a binding is found by comparing sets of numbers, and
  the sets are interned;
- a template compiled once, whose variables are found by position and not by
  name;
- one walk that expands and lowers in the same step, with no tree in between;
- a reference that keeps the spelling of the program and carries the binding it
  was linked to;
- introduced definitions that the collector drops once nothing can name them.

`docs/MACRO_SYSTEM.md` is where most of the material is today. Stage 2 rewrites
it for the new expander, so the record has to come first.

### What stage 1 still gains

Of the 16 issues that stage 1 was to close, 14 are closed, all in today's
expander. What is left, with the nine issues filed on 2027-01-01 for what
this plan had listed without one:

| What | Issue | How it shows | In today's expander? |
|---|---|---|---|
| A library is one body, and so are what one macro makes at top level and a `begin` in an expression there | [#1628] | 42% of the random libraries, 20% of the programs whose macros define things at top level. The new expander has both | no: it expands a form and runs it before it looks at the next one |
| A step of a macro costs the same at every depth | [#667] | `cond` with 3,000 clauses takes 3 to 13 s, by what its tests are, 1,000 nested `let` 2 s, 2,000 of them 7 s. chibi takes at most 0.4 s. In October it was 42 s for the `cond`. A step of a long `cond` still copies the list of the clauses that are left, so both points of the issue are measured | partly, and in the new one again |
| An import in the middle of a form stops the expander, and the load can collect | [#826] | 290 MiB for one library then. The VM's side needs the stop. The tree-walker's window stays, as the issue allows | no |
| A name is resolved once, and a local variable has an identity in place of a name | [#1622], [#1625] | a program reads `t__#0`. The backends differ on a name that is read before its definition | [#1625] perhaps. R7RS allows both answers. A third one, [#1624], is repaired since 2027-01-01: a procedure got a macro object as a value, where a name had become a keyword |

Not in the table, because programs cannot see them: an identifier with a *home*
can be put anywhere, which a transformer needs, and the backends lose their own
lookups by scope in stage 2. The last of the engine's
[repairs](#repairs-of-the-pattern-and-template-engine), extra ellipses, waits for
[decision 5](#decisions-for-the-owner). The random programs also found a fault of
the VM that has nothing to do with the new expander: it went on calling a
standard procedure whose name had become a keyword, also after the name was
defined again. That was repaired on 2027-01-01 ([#1631]).

**What is built.** The syntax object with its scopes, *home* and pending changes,
and the binder table with filing and lookup, as a part of `patina-core` that
nothing uses yet ([#1640]; `docs/GC_DESIGN.md` §9.11 has what the collector does
with them). It is small, everything else in the stage stands on it, and it
decides whether [#667] is won: a step must not copy what is below it. Both checks
of it passed on 2027-01-01:

- It gives the model's answer on 20,000 random sequences of ribs, starts, ends,
  parts, binders, lookups and collections (`scripts/syntax_case/objects.py`).
- A step costs the same at every depth: a `let` in a `let` takes 0.8 µs a level
  at 300, 3,000 and 30,000 levels, in a release build on an M4 Pro. That is the
  work on syntax objects and binders alone, without the matching of patterns and
  what the expander makes of the result.

One thing for the matcher to know. A macro such as `cond`, whose pattern ends in
`clause ...`, makes an object for each clause that is left, at each step, if the
clauses are taken one by one. That is 70 ns a clause, 0.3 s for 3,000 of them. If
the last ellipsis of a pattern takes the rest of the list as one thing, where the
template only hands it on, a step costs the same however many there are.

**The expander's walk** is the second piece: what goes through a program's forms,
expands the macros and decides what each name means. It is in
`crates/patina-frontend/src/expander/`, over a matcher of its own for syntax
objects (`patina-macros/src/syntax_rules.rs`), and has all of today's language:
bodies, splicing forms, libraries, `include`, `cond-expand`, `quasiquote`,
locations and expansion chains. It gives the backends today's kind of code, so
nothing behind it changed. What is left to do is a stack of tasks, and an import
in the middle of a form stops it, as the [stops](#why-the-expander-has-to-stop) need; the
import is still run where it was. A process has one of the two expanders, by
`PATINA_EXPANDER`. What was run on 2027-01-01, on both backends:

| What was run | The new expander |
|---|---|
| The model's 248 small programs, and 11,000 random ones, 1,000 of each of the eleven kinds without procedures (seeds from 60,001) | as the model in all. Before a library was one body, 282 random ones and three small ones differed |
| chibi's suite, Larceny's R7RS and R6RS suites, the smoke tests of the corpus | the same tallies as today's |
| The 152 suite files | the same but for six checks in two of them |
| All Rust tests | the same but for 38, and 3,688 pass. 21 of the 38 look for relinked spellings, which it does not have |
| The random and small programs and the GC differential lane, with a collection at every safe point and the heap's checks | the same |
| Instructions, against today's | A program of 3,000 procedures with macros in them: 25%. Loading `(patina typed)`: 28%, eight other libraries: 39% |
| The programs of [#667] | 2,000 nested `let`: 0.05 s, where today's takes 11 s, and the time grows with the depth alone. `cond` with 3,000 clauses: 1.6 s and not 12 s. It still copies the clauses that are left |

**What the switch had to settle** was done on 2027-01-02, and it is the owner's
decision when to turn it. `scripts/syntax_case/walk_differences.txt` lists what
still does otherwise, each with its reason:

- Eight tests are about the spellings that relinking gives, and go with today's
  expander. About a dozen others have the answer of each expander in them, with
  the reason.
- The VM gets the same code from both for 222,012 definitions and expressions, of
  the 152 suite files and the 161 packages of the corpus, but for 33. In four of
  them a template writes `apply` and the program has an `apply` of its own: the new
  expander knows that the template's is the primitive. In six a procedure is called
  in a `begin` of its own. And 23 are of a library that is refused, from which the
  new expander has run more by then.
- The comparison found one fault, which no test had: a typed form that a macro
  writes was refused where it defines a name that the program has typed as well.
  `typed` asks what its names mean before the form defines them, and the new
  expander has all definitions of a step before it expands any of them. So there
  is `%begin-first`, for what has to be expanded before that.
- It writes `PATINA_SCOPE_TRACE` ([docs/MACRO_SYSTEM.md](../../docs/MACRO_SYSTEM.md)).

What is left is found by the switch alone: on the tree-walker a name that a macro
defines means the program's variable of that name until its definition has run
([#1646]). Today's code cannot tell the two apart there, and the new expander's can.

**Closed since 2026-12-26, in today's expander:** [#1285], [#1295], [#887],
[#1394], [#1508], [#1406], [#1380], [#1421], [#1426], the lookup rule [#1447] with
[#771], [#888] and [#1381], the keywords of one form [#1296], the private keywords
[#1448] with [#874] and [#890], the order in [A body](#a-body) with [#889],
[#1515] and [#1389], the words of a quasiquote's template [#778], `syntax-rules`
without rules [#1286], most of the engine's repairs [#1388], where a definition
may stand, [#855] and [#885], and a name that a library's macro writes and its
library does not bind, [#1598]. Since 2027-01-01 what a literal means, [#1621],
`...` and `_`, [#1623], a name that a body or a `let-syntax` binds twice,
[#1629], where a pattern can have an ellipsis, [#1627], and the kind of a syntax
error, [#1626]. These five answer as the new expander will, which is why they came
first: the two are to be compared. The tests of all of them hold for it too.

### Other tracks and risks

GC stage 5 came first, as decision 17 says, because the type of the syntax
object and the new stops rest on what it settled. The JIT track ([#1207]) has
since rewritten the later passes of the VM's compiler, which choose registers
and boxes, and adds a compiled tier in steps ([#1441]). Stage 1 here gives the
same compiler a second input at its front, beside `alpha_rename`. So the two can
go on at the same time, and the one that lands second adapts. Only the VM's loop
is touched by both, by the compiled tier and by the new stops, so those two
parts should not be worked on at once. The comparison holds either way, because
both expanders go through the same passes. The plans for types ([#1304]) and
proofs ([#1219]) depend on nothing here.

| Risk | How it shows | Then |
|---|---|---|
| The new expander is slower on ordinary programs, which are mostly `syntax-rules` | Instructions to load each library, in stage 1 | Tune it before the switch. If the explicit stack is the reason, see the first row of [Other ways](#other-ways) |
| Two expanders have to be kept in step | Stage 1 takes long | No new form goes into the old one |
| The draft changes before it is ratified | A newer public draft | The version is pinned above. What is most likely to change is in the temporary library |
| Error messages get worse | The tests of carets and expansion chains | They are part of stage 1's comparison |

## Acceptance

- **The draft's examples** become tests. Some cannot work as printed and are
  corrected first: `let-syntax` (2.2) binds `x` and reads `foo`, and its body
  has no expression; `with-return` uses `syntax->datum` for `datum->syntax`
  (3.2) and twice lacks the `lambda` around `syntax-case` (4.6); the definition
  of `identifier-syntax` has a wrong bracket (5); `magic-library` has an empty
  import list (5); in the appendix, `rewrap` reads `e` for `expr`. The
  appendix's `ir-macro-transformer` works, but its `compare` looks a bare symbol
  up where the macro is used, and where it was defined is probably meant.
- **Meetings of names.** The small programs of `scripts/syntax_case/programs.scm`
  get the answers written there, on both backends. The lines that say what Patina
  answers otherwise go away one after the other.
- **Random programs.** `scripts/syntax_case/compare.py` runs the ten kinds on
  Patina beside the model, and none differs. Until stage 4 that is for the eight
  kinds without procedures. [#588] asks for much of this: combinations of macro
  features, and orders of definitions. Gauche 0.9.15 cannot read `#'` and chibi's
  `(chibi syntax-case)` covers only the basics, so for procedures Chez is the
  reference. A program with a library has to be given to Chez as one
  `top-level-program`. At its top level a library's literal that nothing binds
  does not match. CI has the model and not Chez, so that comparison stays a lane
  that is run by hand.
- **Other people's tests.** chibi's for `(chibi syntax-case)` and SRFIs 139 and
  211, and chosen groups of Chez's `mats/8.ms` (Apache 2.0). Larceny has none
  for `(rnrs syntax-case)`.
- **Control.** Rows in `control_flow_matrix.rs` for leaving a transformer, for
  entering its call again before it has returned, and for returning twice. An
  interrupt that arrives while a long form is expanded is raised at the next
  *pause*. Today a `cond` of 600 clauses with `=>` is expanded to its end first,
  which takes seconds.
- **Memory.** Each part of the context that is traced has a test that was seen
  to fail with its trace removed. On the VM the bare and the `eval`'d load stay
  under the ceiling of the default libload, as ruled for the end of point C. The
  stress, differential and zeal lanes run transformers that allocate and
  collect. The steady-state lane gets rows for a macro defined again and again,
  a transformer called again and again, and an expansion abandoned again and
  again.

## Decisions for the Owner

Only what is hard to change later is asked here, and decision 10, because others
wait for it. What the draft demands outright is no question, such as that a
library is one body. What changes by that is under [Backward
Compatibility](#backward-compatibility).

**Decided on 2026-12-27,** each as proposed: 1, 2, 14 and 15, which give the
direction, and 6 and 11, which are issues for today's expander now. [#1447], the
lookup rule, comes before [#1448], the private keywords. The same day 4, 7, 8,
9, 12 and 13 followed, which say what programs may do and what they get.

**Open** are 3, 5 and 10. They can wait: 3 and 10 for stage 3, and 5 for
stage 4.

| | Question | Proposal | State |
|---|---|---|---|
| 1 | A new expander, or today's adapted? | **New,** beside today's until stage 2 | decided |
| 2 | Decision 17 of the GC plan proposes to start after stage 5, with `ExpansionContext` as a root provider. Is that right? | **The time, yes.** But `ExpansionContext` becomes a heap object | decided |
| 3 | Which libraries ship? | **`(r7rs-drafts macro-fascicle)`, `(rnrs syntax-case)`, SRFIs 139 and 213, and part of 211.** Not `(rnrs conditions)` | open |
| 4 | Does a literal match when only one of the two names is bound, and that one as a global? | **No** | decided |
| 5 | A variable stands under more ellipses in the template than in the pattern. Which way does it repeat, in `syntax-rules` too? | **As the draft says** | open |
| 6 | Is a keyword private when a macro defines it at top level? | **Yes,** as variables are since [#427] | decided |
| 7 | Is a second definition of a name in one body an error? | **In a procedure's body, yes. In a library, no** | decided |
| 8 | May `eval` and `load` define something in an immutable environment ([#855])? | **No,** neither a variable nor a keyword | decided |
| 9 | May a library's transformers call procedures of the same library? | **No** | decided |
| 10 | Should Patina have a procedure that returns the source position of a syntax object? | **Not at first** | open |
| 11 | Should the new [lookup rule](#the-rule) come now, as a change to today's expander, and not only with stage 1? | **Yes** | decided |
| 12 | Is a definition in an expression an error, as in `(if #t (define x 1))` ([#885])? | **In a procedure's body and in a library, yes. At the top level of a program, no** | decided |
| 13 | Are `unquote`, `unquote-splicing` and an inner `quasiquote` recognised by their binding ([#778])? | **Yes** | decided |
| 14 | May an identifier carry its [home](#scopes-marks-and-ribs), the namespace it was written in? | **Yes** | decided |
| 15 | May the tree-walker stop evaluating a form in a frame that a host built by hand? | **Yes** | decided |

Three of the answers change what the owner had decided before: 1, 14 and 15.

**1. A new expander.** *Decided 2026-12-27: yes. The pattern and template engine
is kept, and the work starts when the owner wants `syntax-case`.* Adapting would
keep the 22 places that read "no scopes" as "written here", each of which had to
learn about transformers, and names would stay resolved twice. The price of a
new one: about 6,000 lines are replaced, the desugarer's walk and what ties it
to the engine, which is most of the work of this plan. And two expanders are
kept in step until stage 2 is done. No time is estimated. It also takes in
decision 16 of the GC plan of 2026-11-01, by which cheap changes of scopes are a
project beside the GC stages. So [#667] waits for stage 1. Its `cond` of 3,000
clauses took 42 seconds then, and takes up to 13 on 2027-01-01. The other way is
to make such changes cheap in today's expander first, and again in the new one.

**2. The time, and `ExpansionContext`.** *Decided 2026-12-27: yes.* Decision 17
also said "sooner" if an import in the middle of a form takes too much memory. A
root provider would have to be taken back on every way out of a transformer. And
where a program keeps a transformer's continuation, its memory would never go
([What it asks of the GC plan](#what-it-asks-of-the-gc-plan)). On the VM the
heap object also ends the case in which such an import loads its libraries
without any collection ("point C" in the GC plan). The limit of 300 MiB for that
case does not depend on it: stage 5 alone met it on the VM, with 245 MiB at [its
exit](https://github.com/avalonalex/patina/issues/647#issuecomment-8103641584).

**3. Libraries.** The bundling policy covers drafts and SRFIs. It does not name
R6RS, but 17 `(rnrs …)` libraries ship. The first name is the draft's own, and
the draft calls it temporary: once R7RS-large is ratified, programs that import
it have to change. Each of the others can be left out.

**4. Literals.** *Decided 2026-12-27: as proposed.* Example: a library's macro
`times` has the literal `by`, which nothing binds, and a program defines a
variable `by` at top level. Then `(times 2 by 4)` no longer matches the clause
with `by`, and there is no error if another clause fits. chibi, Chez, Racket and
Guile do so. Patina matches today, as Gauche does, and `docs/MACRO_SYSTEM.md`
documents it. A local `by` matches in none of them, and not in Patina either.
R7RS-small leaves the case open: it asks whether both names have "no lexical
binding", and does not say whether a global counts as one. In the draft's
example an imported name counts as bound. With a yes, literals keep a comparison
of their own beside `free-identifier=?`.

**5. Extra ellipses.** The pattern `(x y ...) ...` with the template
`((x y) ...) ...` turns `(a 1 2) (b 3 4)` into `((a 1) (b 2)) ((a 3) (b 4))` in
the draft, in Chez, Racket and Guile, and into `((a 1) (a 2)) ((b 3) (b 4))` in
Patina, chibi and Gauche. The price: the draft's way pairs the names with the
values of each group, so every group must have as many values as there are
groups. `(a 1 2 3)` alone gives `((a 1) (a 2) (a 3))` today and is an error
then. So most macros of this shape stop working and do not just change.
R7RS-small does not allow the shape at all, and in this repository only two
macros have it, in an example that no test runs (`04_ellipsis_complex.scm`).
Today's way is a standard too: SRFI 149, which is final, asks for it in
`(scheme base)`. Patina does not ship that SRFI, and a later note in it says
that neither way is clearly better. The other choice is the draft's way in
`syntax` and today's in `syntax-rules`, with both in one engine.

**6. Private keywords.** *Decided 2026-12-27: yes, as [#1448]. Built
2026-12-29.* The draft asks for it. After `(def-k)`, which expands into
`(define-syntax k …)`, a program could write `(k)` in Patina alone, and that has
stopped working. chibi, Gauche, Chez and Racket also keep the keywords of two
uses apart, and Guile does not. With a no, [#874] and [#890] would have stayed,
and keywords would have needed an exception from the filing rule.

**7. Second definitions.** *Decided 2026-12-27: as proposed.* The Procedural
Fascicle forbids them in a body, in a library and in a program (2.3). In a body
Chez, Racket, Guile and Gauche refuse them, and so does Patina since 2027-01-01
([#1629]). chibi takes the last one. In a library only Chez and Racket refuse
them, and the sample code of SRFI 116, which is in `lib/`, defines two names
twice.

**8. Immutable environments.** *Decided 2026-12-27: as proposed. Built
2026-12-31.* This is option (a) of the issue, for `load` too. Before, `eval`
refused a bare definition and accepted a `define-syntax` inside `begin`, and
`load` accepted everything. In chibi nothing is defined afterwards. Gauche and
Guile accept all of it. An `import` is refused there as well, since it binds
names. Only a host's specifier or `(patina internal syntax)` could have one.

**9. A library's own procedures.** *Decided 2026-12-27: as proposed.* The error
says to put the procedures into a library of their own. The draft leaves the
case undefined, and Chez and Racket refuse it. In Gauche and Guile it works for
a program that imports the macro and fails inside the library. In chibi it
always works, because chibi expands and runs a library form by form. With a yes
Patina has to do that too, and a library is not one body. With the no, a library
written for chibi or Gauche may have to be split in two.

**10. Source positions.** The procedure would be Patina's own, and it can be
added later. Chez, Racket and Guile have one. Three places here would use it:
the proof library, whose manual expects it of this plan, the bundled SRFI 64,
and the plan for types. Error messages do not need it.

**11. The lookup rule now.** *Decided 2026-12-27: yes, as [#1447]. Built
2026-12-29.* It closes [#771], [#888] and [#1381], and it makes the fixes of
[#1296] and [#874] simpler. With a no, such programs would have stayed refused
or wrong until stage 1, a `do` loop at top level with a variable `loop` among
them. The trial made the tree-walker slower, by 1.2% in loading 24 libraries and
by 6% in a loop through a recursive macro ([Evidence](#evidence)). The change
itself does not. On the average of the benchmarks the tree-walker takes 0.8%
fewer instructions, and it takes 0.9% fewer for the libraries and 7% fewer for
such a loop. The VM takes 0.3% fewer for the libraries, and the same as before
on the standard set.

**12. Definitions in expressions.** *Decided 2026-12-27: as proposed. Built
2026-12-31.* The
Procedural Fascicle calls them a violation, and chibi, Guile, Chez and Racket
refuse them everywhere. In a procedure's body only Patina accepted them,
elsewhere Gauche too. No library of `lib`, `test-lib` or the compat corpus has
one. At the top level of a program the fix of [#884] kept them, and
`examples/demo.scm` uses one. To refuse them there as well would change that
example and undo #884.

**13. `unquote` by its binding.** *Decided 2026-12-27: as proposed.* chibi,
Gauche, Guile, Chez and Racket do so. Code that binds `unquote` itself then gets
data, and so does a library that does not import it. The issue leaves this to
the owner, and it reverses §2.6 of `SYNTAX_KEYWORD_BINDINGS_DESIGN.md`. With a
no, these stay the only names that are read by their spelling. For `...` and `_`
the draft leaves no choice.

**14. Home.** *Decided 2026-12-27: yes.* The ruling of 2026-11-20 on [#837] (Q1
(a)) kept such a link out of the identifier, so that its layout stayed as it
was. But a transformer can put an identifier anywhere, and then nothing beside
the form can say where it came from. The word it takes is unused today, so an
identifier stays at 32 bytes. With a no, the output of a transformer cannot name
what its own library keeps private.

**15. Frames of a host.** *Decided 2026-12-27: yes.* The ruling of 2026-11-07 on
[#853] lets the tree-walker go on there, while the VM refuses. Such a frame is
found by name, and resolved code finds a local variable by its identity.
Namespaces that a host makes are not touched. With a no, the tree-walker keeps a
second kind of lookup for these frames alone.

## Backward Compatibility

`syntax-rules` programs that chibi, Gauche, Chez and Racket agree on keep their
meaning or get the right one, but for names that a program uses and then defines
again. There a procedure finds the new meaning, and where that is a keyword, an
error. All of the following comes with stage 1 at the latest, but for the last
three rows: two come with the engine's repairs, and syntax errors with stage 3.
What is cheap comes earlier, in [today's expander](#what-stage-1-still-gains):
what the rows say of [#887] and [#1285] is so since 2026-12-26, but for two
globals of one spelling, which came on 2027-01-01 ([#1621]), and since 2026-12-29 what they say of [#771],
[#874], [#888], [#889], [#890], [#1296] and `sum-from`, and of a body: one that
uses a macro above its definition, that defines a name after a use of an outer
macro of that name, or that ends with a `define-syntax`. Since 2026-12-31 it is
so of a name that a library's macro writes and the library does not bind
([#1598]). What the column *Today* says is of `4ce66894`. The rows that programs
can still tell on 2027-01-01 are those with an issue in [What stage 1 still
gains](#what-stage-1-still-gains), the one on a name that a macro defines inside
an expression, [decision 5](#decisions-for-the-owner) and the last two.

| What | Today | Then |
|---|---|---|
| A name from the use meets the macro's own ([#771], [#888]) | an "ambiguous reference" error, or a wrong capture | the right binding |
| A body, a library, or what one macro expands into at top level uses a macro that it defines further down | what the name means outside, or an error | its own macro. For a library Chez, Racket and Guile do so, while chibi and Gauche go form by form, as Patina does today |
| A body uses an outer macro and then defines the name itself | an error | the earlier use keeps the outer macro |
| A library defines a keyword twice, and a right side between the two uses it | the first | the second, as in Guile |
| A library, or what one macro expands into at top level, uses an imported macro inside a definition, and further down defines the name as a variable | the imported macro, as in chibi and Gauche | its own variable, for a library as in Racket and Guile, and for what one macro makes as in Chez. If the use runs before that definition, that is an error |
| What one macro expands into at top level reads a name before its own definition of that name has run | an error on the VM, the old meaning on the tree-walker | an error, as in Chez, Racket and Guile |
| A part of a top-level form reads a name as a variable, and a later part makes the name a keyword | the macro object | an error, as in Chez and Guile |
| A procedure reads or assigns a global, and a later form makes the name a keyword ([#1624]) | an error, since 2027-01-01. Before, reading gave the macro object, and an assignment made the name a variable again, as in Gauche. The VM still called a standard procedure of Rust of that name | the same. Chez and chibi still read the variable |
| What one macro makes at top level reads a name that means a keyword so far, and further down defines it as a variable ([#1628]) | an error, as in chibi | the new variable, as in Chez and Gauche |
| A macro introduces a name and defines it inside an expression, below a use outside of that | found, as in Gauche | unbound |
| A `begin` in an expression at top level, or a clause of `when` or `cond`, uses a keyword and further down defines its name ([#1628]) | the old keyword, as in Gauche | the new keyword or variable, and an error if the variable is used before its definition has run. Chez and chibi refuse the definition |
| A part of an expression at top level uses a keyword after another part that defines its name as a variable and never runs ([#1628]) | the old keyword, as in Gauche | an error. Chez and chibi refuse the definition |
| A macro binds a variable twice, and an inner macro of it names the first (`sum-from`) | the inner variable: 3 | the one that its text means: 300 |
| A library's macro adds a definition to a body ([#889]) | hidden by the library's keyword of that name | found |
| A library macro names something that its library does not bind ([#1598]). `import` is such a name too | means the program's variable or keyword of that name | unbound, as in chibi, Gauche and Chez |
| A library macro hands a private name of its library to another macro that quotes it, to `case` or to `cond-expand` ([#887]) | another symbol, such as `secret.428` | the name as written |
| A macro defines a keyword at top level ([#874], [#890]) | visible to the program, and shared by all uses | private to the use. A library that exports such a keyword by its bare name fails to load |
| A macro of a `letrec-syntax` uses a variable that the form's own body defines | finds it, as in chibi and Chez | unbound, as in Gauche and Racket: the draft makes that body a body of its own |
| A literal and another binding with the same value ([#1285]) | match | do not match |
| A literal and the same binding under another name, by a renamed import ([#1285]) | match only for some values | match |
| A literal that names a macro of the same `letrec-syntax`, its own one included ([#1296]) | does not match | matches |
| An ellipsis chosen by the program, where a macro writes a macro and another identifier has the same spelling | taken for the ellipsis, mostly an error | told apart |
| A literal, where only one of the two names is bound and as a global | matches | does not ([decision 4](#decisions-for-the-owner)) |
| `else`, `=>`, `...` or `_` in a library that does not import it, and `_` also where something shadows it | taken as the keyword | an ordinary name, as in Chez. So two `_` in one pattern under a variable `_` are a syntax error |
| A body whose last form is a `define-syntax` | the value of the expression before it | unspecified, as in chibi and Gauche |
| Two definitions of one name in a procedure's body, one keyword twice in `let-syntax` | the last one | a syntax error |
| Extra ellipses | as in chibi and Gauche | as in Chez and Racket ([decision 5](#decisions-for-the-owner)) |
| An ellipsis at the start of a list, a rule that does not begin with an identifier | accepted | a syntax error |
| Syntax errors | text only | also the form and its parts. The wording may change, and the message of a `syntax-error` has to be a string |

**Who is affected.** An instrumented copy of today's code was run over all
libraries in `lib` and `test-lib`, the suites, the compat corpus, Larceny's
tests and the integration tests of `patina-tests`, and noted each place that
depends on an answer which changes. (35 of the corpus's 233 libraries do not
load here, even with the patches in `compat/patches`, and were read as text
only.) For the stricter engine some 3,000 `syntax-rules` rules were scanned, and
it refuses none. Four shapes were added to the table after that run, and were
searched for in the text of 553 libraries: a variable with the name of an
imported macro that is used further up, a keyword defined twice, a body that
ends in `define-syntax`, and a macro whose result reads a name before defining
it. No library has one. Apart from tests that pin one of today's answers, three
places need a change:

- `srfi-78` of the corpus names `equal?` in a macro and got the program's,
  because the library imports `(scheme r5rs)`, which in Patina lacked `eq?`,
  `eqv?` and `equal?`. This one is done
  ([#1375](https://github.com/avalonalex/patina/issues/1375)).
- One of Larceny's tests uses `=>` in `(null-environment 5)`, which gets the
  auxiliary keywords.
- Two macros of the example `04_ellipsis_complex.scm`, by [decision
  5](#decisions-for-the-owner).

The record patterns of `(chibi match)`, which is in the corpus, name three
procedures that the library does not bind, such as `is-a?`. Nothing here uses
them.

Two more would follow from other answers of the owner: `(srfi 116)`, if a
library may not define a name twice, and `examples/demo.scm`, if a definition in
an expression is refused at top level.

**For a host** three things change.

- `CoreExpr` and `CoreExprKind` are inside the embedding promise
  (`docs/README.md`), and their variables, assignments, definitions and
  `lambda`s carry scopes. Resolved code gets a type of its own beside them. The
  old one is deprecated when the new expander takes over, at the end of stage 1,
  and the owner says when it goes ([#831]).
- The tree-walker no longer evaluates a form in a frame that the host built
  ([decision 15](#decisions-for-the-owner)).
- A name that a host defines with the value of `else`, or of another keyword, no
  longer matches a library's literal ([#1285]).

A transformer that never ends is stopped by the interrupt handle, like any
program.

**A tool that expands macros itself** cannot run a procedural transformer. The
[plan for types](../TYPED_PRD.md) has such a checker, for `syntax-rules`. It would have
to refuse a program that uses one, unless Patina offers a procedure that returns
the expansion of a form. This design does not include one.

## Scoped Relinking, Sized

*(A record, kept because other documents cite it. It describes today's expander.
In the new one, [home](#scopes-marks-and-ribs) replaces relinking. "Prerequisite
1" and "2" are the numbered points of
[Resolve Once](#resolve-once-before-the-backends). V4 was open until
2026-12-29, as [#874] and [#890]: [#1448] closed it.)*

**Body-definition update (2026-09-26, #269):** V2 is removed; V3 is scope-only
for introduced body definitions, with name visibility recorded before CPS
adds scopes to source-written definitions. V4 preserves body keyword scopes
in both desugaring paths. #269's Scheme rows pin body privacy and
same-expansion access.

**Global-definition update (2026-09-26, #427):** V1 is removed and V3 is
scope-only for introduced globals too. Step 1 is complete: an introduced
variable is reachable by its binding identity, including through generated
library accessors, but not by an unrelated expansion, a source spelling or a
bare export. Caller-supplied names and ordinary forward globals remain
visible. Top-level keyword visibility (V4) is unchanged. The tables below
record the earlier experiment, not the current implementation.

*(Added 2026-09-13, corrected 2026-09-14. Track Q's Q7.5(b) is gated on "a
written design note", and prerequisite 2 above names the same work; this is
that note. The mutation below ran on `main` at `9105d328`. The Patina columns
of the first table were first measured with #318's build and re-measured on
`main` at `42fffa05`, after #321: every answer is unchanged, and the one
mechanism that changed is noted in its row. Oracles: chibi 0.12 and Gauche
0.9.15.)*

Prerequisite 2 says macro-generated macros resolve library-private helpers
*by name*, and that resolved IR must carry those links as bindings. Checked
against the code, the by-name path turns out narrower and less load-bearing
than that statement, so this section starts from measurements rather than from
the constraint as recorded.

### What answers a macro-introduced definition by its spelling

| | Where | What it does |
|---|---|---|
| **V1** | VM, `compile_pipeline` | `env.define_alias(bare, env, renamed)` for each macro-introduced *top-level* definition the renamer renamed. `Environment::get`/`set` consult it after plain bindings, so `LoadGlobal`'s cache-miss path reaches it. |
| **V2** | VM, `alpha_rename::rename_body` | Splices `(define bare renamed)` beside each renamed *body* definition. |
| **V3** | tree-walker, `step.rs` `Define` | `define_scoped_definition`: filed under its scopes *and* visible by name. `get`/`set` read the name-only view; `get_scoped_fallback`/`set_scoped_fallback` refuse it to a scoped reference that rejected it. |
| **V4** | desugarer, `desugar_define_syntax_tagged` | `env.define(name, macro)`: a keyword binds by spelling whatever scopes its name carries. |

V1–V3 exist for one consumer, `link_definition_env_refs`, and their docs say
so. It rewrites a template's free references so they resolve where the macro
was defined; it decides **once per spelling** over `template_symbols`, detects
a candidate with the name-only `def_env.get(name)`, and installs an alias whose
target `(def_env, name)` is looked up by name on every access. A definition
reachable only under its scopes is invisible to all three steps.

V3's table has two more users that are not in scope, and a change to it has to
leave them alone: a parameter written in source (`application.rs`) and an
internal define written in source, which the CPS transform's `define_scopes`
stamps with its body's scopes, are both stored scoped *and* visible by name,
which is how source references reach them. V4 is not a relinking artifact either. The
call never looks at the name's scopes, which makes it #269's `define-syntax`
half and the one expected failure in `introduced-definitions.scm`. It has been
grouped with the family-40 rows as "scopes surviving the renamer"; neither the
code nor the measurement below supports that, and it is fixable in the
desugarer on its own.

### What they serve, measured

| Shape | VM | TW | chibi | Gauche | Reaches V1–V4? |
|---|---|---|---|---|---|
| Jabberwocky in one program (chibi's `r7rs-tests.scm`) | 42 | 42 | 42 | 42 | No, since #321. The VM compiles the reference to the introduced global's identity (#315, `via=scoped`) and the tree-walker reads its scoped table. Before #321 the VM's *desugar-time* read of the same reference, the check for syntax used as a value, found no candidate and fell back by name through V1 (`phase=desugar … cands=0 via=byname`); since #321 it resolves `via=scoped` there too. That fallback only ever answered "not syntax", which a deleted V1 answers as well |
| Track L §6, "a later user global steals it" | 10 | 10 | 10 | 10 | No. Recorded there as 99; the VM's compile-time resolution now picks the introduced global's identity (`via=scoped`), so the user's global never competes, and §6 was stale |
| Track L §6, "two expansions share one binding" | (10 20) | (10 20) | (10 20) | (10 20) | No. Recorded as (20 20); same |
| Jabberwocky in a library, generated macro used inside it | 10 | 10 | 10 | 10 | No: one environment |
| **Jabberwocky in a library, generated macro exported to the program** | **error** | **error** | 10 | 10 | Never reached — below |
| Family 40, `(def-x)` then `(use-x)` | 10 | error | error | error | **V1** |
| Family 40, `use-x` compiled inside a procedure before `(def-x)` runs | 10 | error | error | error | **V1**, at run time |
| A source reference to a top-level introduced define | 1 | 1 | unbound | unbound | V1 / V3 — R7RS §4.3.2 permits either at top level |
| A library exporting a top-level introduced define by its bare name | 1 | 1 | unbound | unbound | V1 / V3 |
| #269, `(let () (def-var) hidden-v)` | 10 | 10 | unbound | unbound | V2 / V3 — a defect, since this is a body |
| #269, `(let () (def-mac) (hidden-m))` | m | m | unbound | unbound | V4 |

The exported-getter row is the shape the by-name path exists for, and it fails
before reaching it. `CompiledMacro::collect_template_symbols` skips
`Template::Literal`, which is how the template compiler emits an identifier
that already carries scopes — exactly the generated macro's reference to the
introduced definition. So it is never a template symbol and never relinked,
and it reaches the program carrying the library's scopes: `PATINA_SCOPE_TRACE`
shows `RESOLVE phase=desugar name="mh" ref={S136,S137} cands=0 … via=unbound`
on both backends. The only record of this was a comment in
`link_definition_env_refs` ("dies earlier at the Template::Literal skip").

**In every measured shape, V1–V3 either answer a reference chibi and Gauche
refuse, or are never reached.**

### Removing them, measured

What depends on the views was measured rather than argued, in a scratch
worktree at `origin/main` (`9105d328`) with three edits:

- **V1:** drop the `env.define_alias(bare, env.clone(), renamed.name)` call in
  `compile_pipeline` (`patina-vm/src/compiler/mod.rs`), keeping the
  `define_introduced_global` call beside it.
- **V2:** in `alpha_rename::rename_body`'s non-top-level arm, push only the
  renamed `Define`, without the `(define bare renamed)` spliced after it.
- **V3:** add `introduced: bool` to `CpsExprKind::Define`, set in the CPS
  transform's `Define` arm from the name's scopes *before* `define_scopes`
  replaces them, and in `step.rs`'s `Define` arm call `define_with_scopes`
  when it is set and `define_scoped_definition` otherwise.

The flag is the part to get right. A first attempt that keyed on non-empty
scopes in `step.rs` alone hid every source-written internal define too, since
`define_scopes` scopes those as well; its 40 failures were all that mistake,
all on the tree-walker, and none are counted here.

| Check | Result |
|---|---|
| `cargo test --all --lib --tests --no-fail-fast` | 1194 passed, 1 failed |
| The one failure | `hygiene.scm`'s three family-40 expected failures pass on the VM — the quarantine reporting a fix |
| chibi's R7RS suite, VM and tree-walker | 1226/1226 each, jabberwocky included |
| The probes above | family 40 refuses on both backends, both variants; #269's `define` half is unbound on both; a top-level source reference is unbound; a library exporting an introduced define fails to load, as it does in chibi and Gauche; the exported getter still errors; #269's `define-syntax` half is unchanged |
| Not run | the Larceny lanes, the suite oracles, the compat corpus |

**Nothing `cargo test` or the chibi lanes cover depends on V1–V3 for a
macro-introduced definition.** The Larceny lanes, the suite oracles and the
compat corpus have not been asked, and they are where third-party code relying
on a bare-name top-level definition would show. On this evidence, deleting the
views closes family 40 and #269's `define` half, and does not need the
relinker fixed first, because the relinker never reached those shapes.

### The design

A macro-introduced definition is reachable through its binding identity — its
name and the scope set it was introduced at — and never through its spelling.
Measured above, that is two independent changes, and a third that only looked
related.

1. **Delete the by-name views.** *(Implemented by #269 and #427,
   2026-09-26.)* V1 and V2 on the VM. On the tree-walker a
   macro-introduced `define` binds at its scopes only, which needs the CPS
   `Define` to carry whether the name was introduced, since `define_scopes`
   erases that today. `define_introduced_global` stays: it is the identity. A
   scoped reference with no scoped candidate still compiles to a bare
   `LoadGlobal`, and with only plain bindings left to answer it the family-40
   rows refuse, including the compiled-before-defined variant that no
   compile-time check could reach. #269's `define` half closes on both
   backends. The doc comments justifying the views go with them
   (`Renamed::global_aliases`, `define_alias`'s bare-name kind,
   `define_scoped_definition`, `rename_body`). What stays: the scoped tables,
   `visible_by_name` for source-written parameters and internal defines, and
   the fallbacks' refusal arms that guard them. Removing those is
   resolve-once's work, not this.
2. **Relink an identifier to a binding.** *(Landed in two parts: #402 /
   #405 on 2026-09-18 made a scoped identifier in `Template::Literal` a
   mention at all — `CompiledMacro::inherited_identifiers` — and #408 on
   2026-09-19 made the alias name the binding. The note after this item says
   how the question it ends on was settled. Step 1 followed in #269 and
   #427: nothing in step 2 leans on the removed by-name views. The relinker
   finds an introduced definition by its identity and falls back to the name
   only where the mention's scopes select what the name reaches.)*
   Needed for the exported getter, and for nothing else measured. `template_symbols` becomes the template's free
   *identifiers*, `(name, scopes)`, taken from `Template::Symbol` and from
   scoped identifiers in `Template::Literal`. Each resolves in the definition
   environment at its own scopes — `get_with_scopes` on the tree-walker's
   table, `for_each_introduced_candidate` for a VM-renamed global (named
   `for_each_introduced_global`, and a scan of every identity, until #613) — and the alias
   installed for it names the binding found: a plain name for a plain or
   renamed global, `(name, scopes)` for a scoped one, which `alias_target`
   then reads with the scoped read rather than `get`. Rewriting stays keyed on
   the expansion scope (family 35's discriminator) and adds the scope set, so
   two occurrences of one spelling from different expansions get different
   aliases. With step 1 landed first there is no by-name view left for this to
   lean on, which is the point.

   One question the step has to settle before it is written. A scoped
   identifier in `Template::Literal` keeps the identity an *outer* macro gave
   it, so the binding it names lives where that outer macro's template was
   written. That need not be the generated macro's definition environment:
   a macro from one library can generate a macro inside another. Resolved in
   the generated macro's environment, such an identifier finds nothing, or a
   different binding of the same spelling. It has to carry the environment
   that gave it its identity, or the step has to show the two cannot differ.
   *Settled 2026-09-19 (#408), by measurement.* The binding a definer
   introduces lives where the definer was **run**, and that is the generated
   macro's definition environment, whichever library wrote the definer: a
   definer owned by one library and run in a second puts `(define total 0)`
   in the second, and the macro it generates there is defined there too. So
   resolving the mention in the generated macro's environment, at the
   mention's own scopes, finds it (`Environment::introduced_definition`). What
   the *writing* library contributes to such a template is its own private
   names — `step` beside `total` in `expansion/template-references.scm`'s
   three-library row — and those are plain bindings the outer expansion's
   relinking had already aliased by the time the inner macro was compiled.
   chibi 0.12 and Gauche 0.9.15 agree with both backends on that row and on a
   three-level generation. As built, only a definition held by the *root* of
   the definition environment's chain is aliased; a scoped binding in a child
   frame is lexical and stays with scoped resolution.
3. **V4, separately:** bind a `define-syntax` at its name's scopes. #269's
   keyword half, and independent of both.

### Behaviour it changes

Everything in the first table moves to the chibi and Gauche answer. Two of those
moves are at top level, where R7RS permits either answer and code written
against Patina could rely on the current one: a source reference to a
macro-introduced definition becomes unbound, and a library exporting one by its
bare name fails to load. So the compat corpus, whose snapshot is known to go
stale silently, has to run against step 1 before it lands, as do the Larceny
lanes and the suite oracles, which the experiment did not run.

### Guards

Step 1: the three family-40 rows in `hygiene.scm` lose `test-expect-fail`, and
new rows pin #269's `define` half in a body and the compiled-before-defined
family-40 variant. Step 2: a new row for the exported getter, with its library
under `test-lib/`. Step 3: the row in `introduced-definitions.scm` loses its
expectation. Required green throughout: `hygiene_matrix.rs`, both chibi lanes
(jabberwocky), SRFI 101's shadowing suite, the three Larceny lanes, the suite
oracles, and the compat corpus.

### What this sizes

Prerequisite 2 does not size the rewrite up. Step 1 is three small deletions, a
flag on one CPS node, and the doc comments that justified them; step 2 is one
desugarer function and its rewrite keying, `collect_template_symbols`, and an
optional scope set on `AliasTarget`. After both, every relinking alias names a
binding and no runtime path answers an introduced definition by its spelling,
which is what the prerequisite asks resolved IR to carry. (The alias this
sizes went with #837's second PR: a relinked identifier's target is a
binding record that travels with the syntax, and `AliasTarget` is deleted.)

What resolve-once still has to solve is elsewhere. The obstacle the Q7 deferral
did not name is that the desugarer's binding table *is* the runtime
`Environment`; then there are the scoped tables and fallbacks that exist for the
tree-walker's per-read resolution; and prerequisite 1, which the pipeline
already meets by resolving per top-level form.

## Deferred Mechanization at the Syntax-Case Boundary (H5)

**Status:** deferred; transferred from the completed
[Track H assurance plan](../ARCHIVE/completed_planning/TRACK_H_HYGIENE_ASSURANCE_PRD.md)
on 2026-09-12. No proof implementation or new toolchain is committed by this
design, and no H5 issue is needed until the rewrite reaches this decision.

*Note of 2026-12-25:* the [hygiene model](#hygiene-model) is a first version of
the specification that point 1 below asks for, and the Python model is a form of
it that can be run. Nothing else has changed.

Revisit mechanization when expansion and resolution have one specified
algorithm and an explicit resolved-IR contract. A separate model of today's
distributed desugarer, relinker and backend fallbacks would need to track
several moving implementations. H4 evaluated that cost and declined an
additional verifier or reference expander for the current architecture.

Lean 4 is a candidate host: Ullrich and de Moura's
[*Beyond Notations: Hygienic Macro Expansion for Theorem Proving Languages*](https://arxiv.org/abs/2001.10490)
(IJCAR 2020; expanded in LMCS 2022) describes the hygienic macro system
implemented in Lean 4. That is relevant design experience, not an existing
correctness proof for Patina or a reason to select a proof assistant before
the specification is settled. The [plan for a small prover in
Scheme](../PROOF_PRD.md) does not take this item over: it is a library to learn
Lean 4 from, and it proves nothing about Patina.

The future evaluation must establish:

1. **Binding specification and scope.** Define identifier identity, literal
   matching, introduced definitions, imports/phases, and generated macros.
   State how late code from `eval`, `load` and the REPL is resolved, and which
   forms, termination assumptions or expansion-fuel bounds are excluded.
2. **Connection to production Rust.** Specify the refinement, extraction or
   executable correspondence that keeps the formal algorithm aligned with the
   shared resolver. List trusted components and assumptions explicitly.
3. **Observable obligations.** Preserve binding relationships under renaming;
   read and assignment must select the same binding; ambiguous or unbound
   accesses must obey their specified outcomes. Keep H1–H3 and the matrix as
   executable checks, including historical failures and known-defect guards.
4. **Cost and maintenance decision.** Compare the candidate tools against the
   actual algorithm, give a scoped pilot and reproducible proof results, and
   name the ongoing contract/toolchain maintenance. A decision against
   mechanization remains valid if its benefit does not justify that cost.

This work belongs to the syntax-case rewrite. Of the runtime defects it was
waiting on, #289–#291 were closed by #316 and triage family 41 by #318 and
#321, and family 40 by #427 on 2026-09-26.

## References

**The specification and what it builds on.**

- [The Macrological Fascicle](https://r7rs.org/large/fascicles/macro/1/) and
  [the Procedural Fascicle](https://r7rs.org/large/fascicles/proc/1/), Public
  Draft #1 of each. Comments go to [the working group's
  tracker](https://codeberg.org/scheme/r7rs/issues). Issues 306, 398 and 404
  there are about points of this design.
- R6RS Standard Libraries, chapter 12, for `syntax-case` and
  `(rnrs syntax-case)`.
- SRFI [139](https://srfi.schemers.org/srfi-139/) (syntax parameters),
  [149](https://srfi.schemers.org/srfi-149/) (extra ellipses),
  [188](https://srfi.schemers.org/srfi-188/) (splicing binding forms),
  [211](https://srfi.schemers.org/srfi-211/) (Scheme macro libraries) and
  [213](https://srfi.schemers.org/srfi-213/) (identifier properties).

**Papers.**

- R. K. Dybvig, R. Hieb, C. Bruggeman, "Syntactic Abstraction in Scheme", 1993:
  marks and substitutions, the model that Chez uses.
- M. Flatt, "[Binding as Sets of
  Scopes](https://www.cs.utah.edu/plt/scope-sets/)", 2016: the model that
  Racket uses. Patina's sets of scopes come from it, and until 2026-12-29 its
  lookup rule did too.

**Expanders to read.**

- Chez Scheme, `s/syntax.ss`: wraps in constant time, lookup by marks, a matcher
  driven by data, properties.
- Racket, `racket/src/expander`: pending scope changes on each node, one-pass
  bodies.
- chibi, `lib/chibi/syntax-case.scm`: 395 lines of Scheme over renaming macros.

**Documents that still describe the earlier plan.** Do not design from them:

- `docs/MACRO_SYSTEM.md`, "Future: syntax-case", says that hygiene is "fully
  compatible" and unchanged.
- `PRD/macro/README.md` has the earlier order of work, and
  `PRD/macro/R7RS_LARGE_GAP_ANALYSIS.md` calls some forms missing that exist and
  the order of expansion done.
- `PRD/macro/CONSECUTIVE_ELLIPSES.md` and
  `PRD/macro/SRFI_149_ADVANCED_MACROS.md` want a Cartesian product where the
  draft has a violation, since no variable has as many ellipses in the pattern.
  The first says that Racket makes one, but Racket 9.3 refuses the template too.
  `PRD/macro/TAIL_PATTERNS.md` plans patterns that work today.
- `PRD/macro/SYNTAX_KEYWORD_BINDINGS_DESIGN.md` §2.6 keeps `unquote` recognised
  by name ([decision 13](#decisions-for-the-owner)).
- `PRD/future/BINDING_OBJECTS_DESIGN.md`, Phase 4, has another
  `ExpansionContext`, over the subset rule.
- `PRD/TRACK_Q_QUALITY_PRD.md`, at the end of Q7, says that `eval`, `load` and
  the REPL need names to be looked up at run time. `PRD/PARALLEL_TRACKS.md`, B5,
  names a file that does not exist.
- `PRD/macro/spec/R7RS_LARGE_MACRO_FASCICLE.md` is a summary with section
  numbers of its own, and not the draft's text.

**Places that say point C is deferred for good.** They change when it ends:

- comments in `vm_state.rs`, `control.rs`, `library_support.rs` and the
  tree-walker's `application.rs`;
- the tests `rooted_loading.rs` and `file_descriptors.rs`, and the probe
  `libload-point-c`, which retires;
- `docs/GC_DESIGN.md` §5.2, §6 (a load after `EMFILE`), §7, and §9.10, which
  leaves out the scope sets of a form being expanded because nothing is
  collected then; `docs/TEST_ORGANIZATION.md`;
- `PRD/GC_PRD.md`: "Points A–D" in its list of terms, F3 in §9.6, §11.3, step 4
  of §17.3, K16, decision 17, and the syntax-case item among the document
  updates of §19.

[#424]: https://github.com/avalonalex/patina/issues/424
[#427]: https://github.com/avalonalex/patina/issues/427
[#438]: https://github.com/avalonalex/patina/issues/438
[#580]: https://github.com/avalonalex/patina/issues/580
[#588]: https://github.com/avalonalex/patina/issues/588
[#667]: https://github.com/avalonalex/patina/issues/667
[#771]: https://github.com/avalonalex/patina/issues/771
[#778]: https://github.com/avalonalex/patina/issues/778
[#779]: https://github.com/avalonalex/patina/issues/779
[#782]: https://github.com/avalonalex/patina/issues/782
[#788]: https://github.com/avalonalex/patina/issues/788
[#826]: https://github.com/avalonalex/patina/issues/826
[#831]: https://github.com/avalonalex/patina/issues/831
[#834]: https://github.com/avalonalex/patina/issues/834
[#836]: https://github.com/avalonalex/patina/issues/836
[#837]: https://github.com/avalonalex/patina/issues/837
[#853]: https://github.com/avalonalex/patina/issues/853
[#855]: https://github.com/avalonalex/patina/issues/855
[#874]: https://github.com/avalonalex/patina/issues/874
[#884]: https://github.com/avalonalex/patina/issues/884
[#885]: https://github.com/avalonalex/patina/issues/885
[#887]: https://github.com/avalonalex/patina/issues/887
[#888]: https://github.com/avalonalex/patina/issues/888
[#889]: https://github.com/avalonalex/patina/issues/889
[#890]: https://github.com/avalonalex/patina/issues/890
[#948]: https://github.com/avalonalex/patina/issues/948
[#1052]: https://github.com/avalonalex/patina/issues/1052
[#1057]: https://github.com/avalonalex/patina/issues/1057
[#1059]: https://github.com/avalonalex/patina/issues/1059
[#1207]: https://github.com/avalonalex/patina/issues/1207
[#1219]: https://github.com/avalonalex/patina/issues/1219
[#1285]: https://github.com/avalonalex/patina/issues/1285
[#1286]: https://github.com/avalonalex/patina/issues/1286
[#1295]: https://github.com/avalonalex/patina/issues/1295
[#1296]: https://github.com/avalonalex/patina/issues/1296
[#1304]: https://github.com/avalonalex/patina/issues/1304
[#1380]: https://github.com/avalonalex/patina/issues/1380
[#1381]: https://github.com/avalonalex/patina/issues/1381
[#1388]: https://github.com/avalonalex/patina/issues/1388
[#1389]: https://github.com/avalonalex/patina/issues/1389
[#1394]: https://github.com/avalonalex/patina/issues/1394
[#1406]: https://github.com/avalonalex/patina/issues/1406
[#1421]: https://github.com/avalonalex/patina/issues/1421
[#1426]: https://github.com/avalonalex/patina/issues/1426
[#1441]: https://github.com/avalonalex/patina/issues/1441
[#1447]: https://github.com/avalonalex/patina/issues/1447
[#1448]: https://github.com/avalonalex/patina/issues/1448
[#1508]: https://github.com/avalonalex/patina/issues/1508
[#1515]: https://github.com/avalonalex/patina/issues/1515
[#1598]: https://github.com/avalonalex/patina/issues/1598
[#1620]: https://github.com/avalonalex/patina/issues/1620
[#1621]: https://github.com/avalonalex/patina/issues/1621
[#1622]: https://github.com/avalonalex/patina/issues/1622
[#1623]: https://github.com/avalonalex/patina/issues/1623
[#1624]: https://github.com/avalonalex/patina/issues/1624
[#1631]: https://github.com/avalonalex/patina/issues/1631
[#1640]: https://github.com/avalonalex/patina/issues/1640
[#1646]: https://github.com/avalonalex/patina/issues/1646
[#1625]: https://github.com/avalonalex/patina/issues/1625
[#1626]: https://github.com/avalonalex/patina/issues/1626
[#1627]: https://github.com/avalonalex/patina/issues/1627
[#1628]: https://github.com/avalonalex/patina/issues/1628
[#1629]: https://github.com/avalonalex/patina/issues/1629
