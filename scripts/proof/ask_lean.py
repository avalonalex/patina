#!/usr/bin/env python3
"""Ask Lean's own kernel about the declarations of the suite.

    cd scripts/proof
    patina -I ../../lib write-recursors.scm ../../crates/patina-tests/tests/scheme/proof/check.scm > recursors
    ask_lean.py [--before-4.38] [recursors] > corpora.lean

    ask_lean.py [--before-4.38] --declarations declarations > theorems.lean

writes a Lean file with the lists `good` and `bad` of the suite's check.scm and `paradoxes` of its
paradox.scm in it.  That file turns each declaration into Lean's Expr and hands it to Lean's kernel,
in an environment that is empty at the start.  Nothing of Lean's front end takes part.  Run it with
`lean corpora.lean`, or paste it into https://live.lean-lang.org.  It prints every verdict that is
not the one the tests expect, what Lean says about each declaration it refuses, and the numbers.
With 4.38 all verdicts are as expected.  Given the recursors our kernel made, it compares each with
the one that Lean's kernel made: its type, its counts and its rules for computing.

The second form asks about a file of declarations, as `write-declarations` writes it.

`Nat` gets another name on the way, so that Lean's built-in arithmetic stays out of it, but not where
numbers are written in one piece: those belong to `Nat`.  From 4.38 on the kernel wants to be told five
facts about an inductive type and checks them.  The file asks for as much as the kernel will grant, or for
what the declaration claims.
"""
import re, sys
import oracle
def quoted(name, forms):
    """These forms for Lean, and how many of them it should find."""
    text = ' '.join(re.sub(r'(?<![\w])Nat(?![\w])', 'NAT', t) if '(lit ' in t else t for t in map(oracle.write, forms))
    assert '"#' not in text
    return 'def %s := readAll r#"%s"# %d\n' % (name, text, len(forms))
def in_file(name):
    with open(name, encoding='utf-8') as f: return oracle.read(f.read())
NEW = '--before-4.38' not in sys.argv
WRITTEN = '--declarations' in sys.argv
RECURSORS = [a for a in sys.argv[1:] if a[0] != '-']
print('''import Lean
open Lean

inductive Sexp where
  | atom (s : String)
  | list (xs : List Sexp)
deriving Inhabited

partial def readAll (text : String) (count : Nat) : List Sexp :=
  let all := go text.toList [[]]
  if all.length == count then all else panic! s!"NOT AS EXPECTED: {all.length} of {count} read"
where
  push (x : Sexp) : List (List Sexp) → List (List Sexp)
    | top :: rest => (x :: top) :: rest
    | [] => [[x]]
  go : List Char → List (List Sexp) → List Sexp
    | [], st => (st.headD []).reverse
    | '(' :: cs, st => go cs ([] :: st)
    | ')' :: cs, top :: rest => go cs (push (.list top.reverse) rest)
    | '"' :: cs, st =>
      let s := cs.takeWhile (· != '"')
      go (cs.drop (s.length + 1)) (push (.atom (String.ofList s)) st)
    | c :: cs, st =>
      if c.isWhitespace then go cs st else
      let w := (c :: cs).takeWhile fun c => !(c.isWhitespace || c == '(' || c == ')')
      go ((c :: cs).drop w.length) (push (.atom (String.ofList w)) st)

def name (s : String) : Name :=
  (s.splitOn ".").foldl (fun n p => .str n (if p == "Nat" then "Num" else if p == "NAT" then "Nat" else p)) .anonymous

def times {α : Type} (f : α → α) : Nat → α → α
  | 0, x => x
  | n + 1, x => f (times f n x)

partial def level : Sexp → Level
  | .atom s => match s.toNat? with
    | some n => times .succ n .zero
    | none => .param (.mkSimple s)
  | .list [.atom "succ", l] => .succ (level l)
  | .list [.atom "max", a, b] => .max (level a) (level b)
  | .list [.atom "imax", a, b] => .imax (level a) (level b)
  | _ => panic! "not a level"

mutual
partial def term (scope : List String) : Sexp → Expr
  | .atom s => match scope.idxOf? s with
    | some i => .bvar i
    | none =>
      if s == "Prop" then .sort .zero else if s == "Type" then .sort (.succ .zero) else
      match s.toNat? with
      | some n => times (.app (.const (name "Nat.succ") [])) n (.const (name "Nat.zero") [])
      | none => .const (name s) []
  | .list (.atom "@" :: .atom c :: ls) => .const (name c) (ls.map level)
  | .list [.atom "lit", .atom n] => .lit (.natVal n.toNat!)
  | .list [.atom "proj", .atom c, .atom i, t] => .proj (name c) i.toNat! (term scope t)
  | .list [.atom "Sort", l] => .sort (level l)
  | .list [.atom "Type", l] => .sort (.succ (level l))
  | .list [.atom "forall", .list bs, b] => binders (.forallE · · · .default) scope bs b
  | .list [.atom "fun", .list bs, b] => binders (.lam · · · .default) scope bs b
  | .list [.atom "->", a] => term scope a
  | .list (.atom "->" :: a :: rest) =>
    .forallE `x (term scope a) (term ("" :: scope) (.list (.atom "->" :: rest))) .default
  | .list [.atom "let", .list [.list [.atom x, t, v]], b] =>
    .letE (.mkSimple x) (term scope t) (term scope v) (term (x :: scope) b) false
  | .list (f :: args) => mkAppN (term scope f) (args.map (term scope)).toArray
  | .list [] => panic! "an empty list"
partial def binders (mk : Name → Expr → Expr → Expr) (scope : List String) : List Sexp → Sexp → Expr
  | [], b => term scope b
  | .list [.atom x, t] :: bs, b => mk (.mkSimple x) (term scope t) (binders mk (x :: scope) bs b)
  | _, _ => panic! "not a binder"
end

structure State where
  env : Kernel.Environment
  heights : Std.HashMap Name UInt32 := {}

def message : Kernel.Exception → String
  | .unknownConstant _ n => s!"unknown constant {n}"
  | .alreadyDeclared _ n => s!"already declared {n}"
  | .declTypeMismatch .. => "declaration type mismatch"
  | .declHasFVars .. => "declaration has free variables"
  | .funExpected .. => "function expected"
  | .typeExpected .. => "type expected"
  | .letTypeMismatch .. => "let type mismatch"
  | .appTypeMismatch .. => "application type mismatch"
  | .thmTypeIsNotProp .. => "the type of a theorem is not a proposition"
  | .deterministicTimeout => "deterministic timeout"
  | .deepRecursion => "deep recursion"
  | .other m => m
  | _ => "another error"

def add (st : State) (d : Declaration) : Except String State :=
  match st.env.addDeclCore 200000000 0 d none with
  | .ok env => .ok { st with env }
  | .error e => .error (message e)
''')
if NEW:
    print('''/-- Hand over an inductive type, with as many of the five facts as the kernel grants. -/
def addInductive (st : State) (us : List Name) (n : Nat) (name : Name) (type : Expr)
    (ctors : List Constructor) : Except String State :=
  let try' := fun (hasLargeElim, isK, hasEta, hasProjections, isImpredicative) =>
    let t := { name, type, ctors, isImpredicative, isK, hasProjections, hasEta, hasLargeElim }
    add st (.inductDecl us n [t] false)
  let both := [true, false]
  let all := both.flatMap fun a => both.flatMap fun b => both.flatMap fun c => both.flatMap fun d =>
    [(a, b, c, d, false), (a, b, c, d, true)]
  match all.findSome? (fun t => (try' t).toOption) with
  | some st => .ok st
  | none => try' (false, false, false, false, false)

/-- The same with these facts and no others. -/
def addClaimed (st : State) (us : List Name) (n : Nat) (name : Name) (type : Expr)
    (ctors : List Constructor) (claims : List Sexp) : Except String State :=
  let has (s : String) := claims.any fun | .atom c => c == s | _ => false
  let (isImpredicative, isK) := (has "impredicative", has "K")
  let (hasProjections, hasEta, hasLargeElim) := (has "projections", has "eta", has "large-elimination")
  let t := { name, type, ctors, isImpredicative, isK, hasProjections, hasEta, hasLargeElim }
  add st (.inductDecl us n [t] false)
''')
else:
    print('''def addInductive (st : State) (us : List Name) (n : Nat) (name : Name) (type : Expr)
    (ctors : List Constructor) : Except String State :=
  add st (.inductDecl us n [{ name, type, ctors }] false)

def addClaimed (_ : State) (_ : List Name) (_ : Nat) (_ : Name) (_ : Expr)
    (_ : List Constructor) (_ : List Sexp) : Except String State :=
  .error "no claims before 4.38"
''')
print('''def params (us : List Sexp) : List Name :=
  us.map fun | .atom s => .mkSimple s | _ => .anonymous

/-- Hand over one declaration.  `term` reads its terms. -/
def declare (st : State) (d : Sexp) (term : Sexp → Expr := term []) : Except String State :=
  match d with
  | .list [.atom "axiom", .atom n, .list us, t] =>
    add st (.axiomDecl { name := name n, levelParams := params us, type := term t, isUnsafe := false })
  | .list [.atom "def", .atom n, .list us, t, v]
  | .list [.atom "definition", .atom n, .list us, t, v] => do
    let value := term v
    let h := value.foldConsts 0 fun c h => max h (st.heights.getD c 0)
    let st ← add st (.defnDecl { name := name n, levelParams := params us, type := term t, value,
                                 hints := .regular (h + 1), safety := .safe })
    return { st with heights := st.heights.insert (name n) (h + 1) }
  | .list [.atom "theorem", .atom n, .list us, t, v] =>
    add st (.thmDecl { name := name n, levelParams := params us, type := term t, value := term v })
  | .list [.atom "opaque", .atom n, .list us, t, v] =>
    add st (.opaqueDecl { name := name n, levelParams := params us, type := term t, value := term v, isUnsafe := false, all := [name n] })
  | .list (.atom "inductive" :: .atom n :: .list us :: .atom k :: t :: cs) =>
    addInductive st (params us) k.toNat! (name n) (term t) (cs.map ctor)
  | .list [.atom "claims", .list fs, .list (.atom "inductive" :: .atom n :: .list us :: .atom k :: t :: cs)] =>
    addClaimed st (params us) k.toNat! (name n) (term t) (cs.map ctor) fs
  | .list [.atom "quotient"] => add st .quotDecl
  | _ => .error "not a declaration"
where
  ctor : Sexp → Constructor
    | .list [.atom c, t] => { name := name c, type := term t }
    | _ => panic! "not a constructor"

/-- A term as `write-declarations` writes it. -/
partial def written : Sexp → Expr
  | .list [.atom "var", .atom i] => .bvar i.toNat!
  | .list [.atom "sort", l] => .sort (level l)
  | .list (.atom "const" :: .atom c :: ls) => .const (name c) (ls.map level)
  | .list [.atom "app", f, a] => .app (written f) (written a)
  | .list [.atom "fun", .atom x, a, b] => .lam (.mkSimple x) (written a) (written b) .default
  | .list [.atom "forall", .atom x, a, b] => .forallE (.mkSimple x) (written a) (written b) .default
  | .list [.atom "let", .atom x, a, v, b] =>
    .letE (.mkSimple x) (written a) (written v) (written b) false
  | .list [.atom "lit", .atom n] => .lit (.natVal n.toNat!)
  | .list [.atom "proj", .atom c, .atom i, t] => .proj (name c) i.toNat! (written t)
  | _ => panic! "not a term"

/-- What differs between our recursor and Lean's, names of variables aside.  Ours is in core notation. -/
def differences (env : Kernel.Environment) : Sexp → List String
  | .list [.atom n, .list us, t, .atom ps, .atom is, .atom ms, .atom k, .list rules] =>
    match env.find? (name n) with
    | some (.recInfo v) =>
      let same (x : Sexp) (y : Expr) :=
        (term [] x).instantiateLevelParams (params us) (v.levelParams.map .param) == y
      (if us.length == v.levelParams.length then [] else ["level parameters"]) ++
      (if same t v.type then [] else ["type"]) ++
      (if (ps.toNat!, is.toNat!, ms.toNat!, 1) == (v.numParams, v.numIndices, v.numMinors, v.numMotives)
        then [] else ["counts"]) ++
      (if (k == "K") == v.k then [] else ["K"]) ++
      (if rules.length == v.rules.length then [] else ["number of rules"]) ++
      (rules.zip v.rules).filterMap fun
        | (.list [.atom c, r], w) => if name c == w.ctor && same r w.rhs then none else some s!"rule for {c}"
        | _ => some "a rule"
    | _ => ["Lean has none"]
  | _ => ["not a recursor"]

def called : Sexp → String
  | .list (_ :: .atom n :: _) => n
  | .list [_, _, .list (_ :: .atom n :: _)] => n
  | _ => "quotient"
''')
if WRITTEN:
    print(quoted('declarations', oracle.in_file(RECURSORS[0])))
    print('''#eval show IO Unit from do
  let mut st : State := { env := (← mkEmptyEnvironment).toKernelEnv }
  let mut ok := 0
  for d in declarations do
    match declare st d written with
    | .ok st' => st := st'; ok := ok + 1
    | .error e => IO.println s!"NOT AS EXPECTED: {called d}: {e}"
  IO.println s!"{ok} of {declarations.length} accepted by the kernel of Lean {Lean.versionString}"''')
    sys.exit()
for name, forms in zip(('good', 'bad', 'paradox'), oracle.corpora()): print(quoted(name, forms))
if RECURSORS: print(quoted('recursors', in_file(RECURSORS[0])))
print('''#eval show IO Unit from do
  let empty : State := { env := (← mkEmptyEnvironment).toKernelEnv }
  let mut st := empty
  let mut ok := 0
  for d in good do
    match declare st d with
    | .ok st' => st := st'; ok := ok + 1
    | .error e => IO.println s!"NOT AS EXPECTED: good {called d}: {e}"
  IO.println s!"good: {ok} of {good.length} accepted"
@@RECURSORS@@  let mut refused := 0
  let mut known := 0
  for entry in bad do
    let .list (.atom label :: ds) := entry | continue
    if label.startsWith "only here" then continue
    for d in ds.dropLast do
      match declare st d with
      | .ok st' => st := st'
      | .error e => IO.println s!"NOT AS EXPECTED: before {label}: {called d}: {e}"
    match declare st ds.getLast! with
    | .ok st' =>
      st := st'
      if label.startsWith "Lean accepts it" then
        known := known + 1
        IO.println s!"  accepted: {label}"
      else
        IO.println s!"NOT AS EXPECTED: accepted: {label}"
    | .error e => refused := refused + 1; IO.println s!"  {label}: {e}"
  IO.println s!"bad: {bad.length}: {refused} refused, {known} accepted that this library refuses"
  let mut stopped := 0
  for entry in paradox do
    let .list (.atom guard :: .atom _ :: ds) := entry | continue
    let mut now := empty
    let mut verdict := if guard == "standard-numbers" then "accepted: Lean believes that whatever is called Nat has the numbers"
      else "NOT AS EXPECTED: False is a theorem"
    for d in ds do
      match declare now d with
      | .ok next => now := next
      | .error e => verdict := s!"refused at {called d}: {e}"; stopped := stopped + 1; break
    IO.println s!"  {guard}: {verdict}"
  IO.println s!"paradox: {stopped} of {paradox.length} refused, one accepted that this library refuses"
  IO.println s!"Lean {Lean.versionString}"'''.replace('@@RECURSORS@@', '''  let mut same := 0
  for r in recursors do
    match differences st.env r with
    | [] => same := same + 1
    | ds => IO.println s!"NOT AS EXPECTED: recursor {match r with | .list (.atom n :: _) => n | _ => ""}: {ds}"
  IO.println s!"recursors: {same} of {recursors.length} the same"
''' if RECURSORS else ''))
