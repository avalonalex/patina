/-
Write theorems of Lean, with all that they need, in the format of `lean4export`, version 3.2.0.
`lib/patina/proof/lean.scm` reads it, and `scripts/proof/check_lean.scm` checks it.

This wants Lean 4.38 or later: only from then on the kernel notes five facts about an inductive
type, and the format has them.  Paste all of it into https://live.lean-lang.org, write the names of
your theorems into the last line, and copy what it prints into a file.  `lean4export` itself does
the same for whole libraries.  Here notes that Lean's front end left in a term are not written.  Types
that are defined together, or nested, come one by one, and our checker declines them.
-/
import Lean
open Lean

namespace Export

/-- What has been written already, and under which number. -/
structure Written where
  names : Std.HashMap Name Nat := ({} : Std.HashMap Name Nat).insert .anonymous 0
  levels : Std.HashMap Level Nat := ({} : Std.HashMap Level Nat).insert .zero 0
  terms : Std.HashMap Expr Nat := {}
  declared : NameSet := {}
  lines : Array String := #[]

abbrev M := ReaderT Environment (StateM Written)

def line (key : String) (value : Json) (more : List (String × Json) := []) : M Unit :=
  modify fun s => { s with lines := s.lines.push (Json.mkObj ((key, value) :: more)).compress }

partial def name (n : Name) : M Nat := do
  if let some i := (← get).names[n]? then return i
  let (kind, value) ← match n with
    | .str pre s => pure ("str", Json.mkObj [("pre", toJson (← name pre)), ("str", toJson s)])
    | .num pre k => pure ("num", Json.mkObj [("pre", toJson (← name pre)), ("i", toJson k)])
    | .anonymous => unreachable!
  let i := (← get).names.size
  modify fun s => { s with names := s.names.insert n i }
  line kind value [("in", toJson i)]
  return i

partial def level (l : Level) : M Nat := do
  if let some i := (← get).levels[l]? then return i
  let (kind, value) ← match l with
    | .succ a => pure ("succ", toJson (← level a))
    | .max a b => pure ("max", toJson [← level a, ← level b])
    | .imax a b => pure ("imax", toJson [← level a, ← level b])
    | .param n => pure ("param", toJson (← name n))
    | _ => panic! "a level that is not finished"
  let i := (← get).levels.size
  modify fun s => { s with levels := s.levels.insert l i }
  line kind value [("il", toJson i)]
  return i

def binderInfo : BinderInfo → String
  | .default => "default"
  | .implicit => "implicit"
  | .strictImplicit => "strictImplicit"
  | .instImplicit => "instImplicit"

partial def term (e : Expr) : M Nat := do
  if let .mdata _ e := e then return ← term e
  if let some i := (← get).terms[e]? then return i
  let binder (n : Name) (t b : Expr) (info : BinderInfo) : M Json := do
    return Json.mkObj [("name", toJson (← name n)), ("type", toJson (← term t)), ("body", toJson (← term b)),
      ("binderInfo", toJson (binderInfo info))]
  let (kind, value) ← match e with
    | .bvar i => pure ("bvar", toJson i)
    | .sort l => pure ("sort", toJson (← level l))
    | .const n us => pure ("const", Json.mkObj [("name", toJson (← name n)), ("us", toJson (← us.mapM level))])
    | .app f a => pure ("app", Json.mkObj [("fn", toJson (← term f)), ("arg", toJson (← term a))])
    | .lam n t b info => pure ("lam", ← binder n t b info)
    | .forallE n t b info => pure ("forallE", ← binder n t b info)
    | .letE n t v b nondep =>
      pure ("letE", Json.mkObj [("name", toJson (← name n)), ("type", toJson (← term t)), ("value", toJson (← term v)),
        ("body", toJson (← term b)), ("nondep", toJson nondep)])
    | .proj n i s =>
      pure ("proj", Json.mkObj [("typeName", toJson (← name n)), ("idx", toJson i), ("struct", toJson (← term s))])
    | .lit (.natVal k) => pure ("natVal", toJson (toString k))
    | .lit (.strVal s) => pure ("strVal", toJson s)
    | _ => panic! "a term that is not finished"
  let i := (← get).terms.size
  modify fun s => { s with terms := s.terms.insert e i }
  line kind value [("ie", toJson i)]
  return i

/-- What each declaration says first. -/
def start (v : ConstantVal) : M (List (String × Json)) := do
  return [("name", toJson (← name v.name)), ("levelParams", toJson (← v.levelParams.mapM name)),
    ("type", toJson (← term v.type))]

/-- The constants in a term.  A number needs `Nat`, though it does not say so. -/
def needs (e : Expr) : Array Name :=
  let used := e.getUsedConstants
  if (e.find? fun | .lit (.natVal _) => true | _ => false).isSome then used.push ``Nat else used

mutual
partial def before (es : List Expr) : M Unit :=
  for e in es do
    for n in needs e do declaration n

partial def declaration (n : Name) : M Unit := do
  if (← get).declared.contains n then return
  let some info := (← read).find? n | panic! s!"no declaration has the name {n}"
  match info with
  | .ctorInfo v => return ← declaration v.induct
  | .recInfo v => return ← declaration v.getMajorInduct
  | .quotInfo _ => return ← quotients
  | _ => pure ()
  modify fun s => { s with declared := s.declared.insert n }
  let all (ns : List Name) : M (String × Json) := return ("all", toJson (← ns.mapM name))
  match info with
  | .axiomInfo v =>
    before [v.type]
    line "axiom" (Json.mkObj ((← start v.toConstantVal) ++ [("isUnsafe", toJson v.isUnsafe)]))
  | .thmInfo v =>
    before [v.type, v.value]
    line "thm" (Json.mkObj ((← start v.toConstantVal) ++ [("value", toJson (← term v.value)), ← all v.all]))
  | .opaqueInfo v =>
    before [v.type, v.value]
    line "opaque" (Json.mkObj ((← start v.toConstantVal) ++
      [("value", toJson (← term v.value)), ("isUnsafe", toJson v.isUnsafe), ← all v.all]))
  | .defnInfo v =>
    before [v.type, v.value]
    let hints := match v.hints with
      | .opaque => toJson "opaque"
      | .abbrev => toJson "abbrev"
      | .regular h => Json.mkObj [("regular", toJson h.toNat)]
    let safety := match v.safety with | .safe => "safe" | .unsafe => "unsafe" | .partial => "partial"
    line "def" (Json.mkObj ((← start v.toConstantVal) ++
      [("value", toJson (← term v.value)), ("hints", hints), ("safety", toJson safety), ← all v.all]))
  | .inductInfo v => inductiveType v
  | _ => unreachable!

partial def quotients : M Unit := do
  let parts := [("type", ``Quot), ("ctor", ``Quot.mk), ("lift", ``Quot.lift), ("ind", ``Quot.ind)]
  modify fun s => { s with declared := parts.foldl (fun d p => d.insert p.2) s.declared }
  declaration ``Eq
  let mut found := []
  for (kind, n) in parts do
    let some (.quotInfo v) := (← read).find? n | panic! "no quotients"
    found := found ++ [Json.mkObj (("kind", toJson kind) :: (← start v.toConstantVal))]
  for x in found do line "quot" x

partial def inductiveType (v : InductiveVal) : M Unit := do
  let env ← read
  let constructors := v.ctors.filterMap fun c => match env.find? c with | some (.ctorInfo c) => some c | _ => none
  let some (.recInfo r) := env.find? (mkRecName v.name) | panic! "no recursor"
  modify fun s => { s with declared := (r.name :: v.ctors).foldl (·.insert ·) s.declared }
  before (v.type :: constructors.map (·.type))
  let mut cs := []
  for c in constructors do
    cs := cs ++ [Json.mkObj ((← start c.toConstantVal) ++
      [("induct", toJson (← name c.induct)), ("cidx", toJson c.cidx), ("numParams", toJson c.numParams),
       ("numFields", toJson c.numFields), ("isUnsafe", toJson c.isUnsafe)])]
  let mut rules := []
  for rule in r.rules do
    rules := rules ++ [Json.mkObj [("ctor", toJson (← name rule.ctor)), ("nfields", toJson rule.nfields),
      ("rhs", toJson (← term rule.rhs))]]
  let recursor := Json.mkObj ((← start r.toConstantVal) ++
    [("all", toJson (← r.all.mapM name)), ("numParams", toJson r.numParams), ("numIndices", toJson r.numIndices),
     ("numMotives", toJson r.numMotives), ("numMinors", toJson r.numMinors), ("rules", toJson rules),
     ("k", toJson r.k), ("isUnsafe", toJson r.isUnsafe)])
  let type := Json.mkObj ((← start v.toConstantVal) ++
    [("numParams", toJson v.numParams), ("numIndices", toJson v.numIndices), ("all", toJson (← v.all.mapM name)),
     ("ctors", toJson (← v.ctors.mapM name)), ("numNested", toJson v.numNested), ("isRec", toJson v.isRec),
     ("isUnsafe", toJson v.isUnsafe), ("isImpredicative", toJson v.isImpredicative), ("isK", toJson v.isK),
     ("hasProjections", toJson v.hasProjections), ("hasEta", toJson v.hasEta),
     ("hasLargeElim", toJson v.hasLargeElim)])
  line "inductive" (Json.mkObj [("types", toJson [type]), ("ctors", toJson cs), ("recs", toJson [recursor])])
end

def theorems (names : List Name) : CoreM String := do
  let header := Json.mkObj [("meta", Json.mkObj
    [("exporter", Json.mkObj [("name", "scripts/proof/export.lean"), ("version", "1")]),
     ("lean", Json.mkObj [("version", Lean.versionString), ("githash", Lean.githash)]),
     ("format", Json.mkObj [("version", "3.2.0")])])]
  let ((), written) := ((names.forM declaration).run (← getEnv)).run {}
  return "\n".intercalate (header.compress :: written.lines.toList)

end Export

#eval do IO.println (← Export.theorems [``Nat.add_comm])
