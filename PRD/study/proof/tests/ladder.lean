/-
The ladder of theorems of ladder.scm, in Lean 4.  Paste it into
https://live.lean-lang.org/ and put the cursor on a line to see the goal there.
Checked with Lean 4.37.1 and 4.38.0-rc2.

Everything is in a namespace, because Lean's library has most of it already.
-/
namespace Ladder

/-! ### A. Functions only -/

theorem id_imp (p : Prop) : p → p := fun h => h
theorem const_imp (p q : Prop) : p → q → p := fun hp _ => hp
theorem comp_imp (p q r : Prop) : (p → q) → (q → r) → p → r :=
  fun f g hp => g (f hp)
theorem s_imp (p q r : Prop) : (p → q → r) → (p → q) → p → r :=
  fun f g hp => f hp (g hp)

/-! ### B. And, or, not -/

theorem And.symm (p q : Prop) : p ∧ q → q ∧ p :=
  fun h => And.intro (And.right h) (And.left h)
theorem Or.symm (p q : Prop) : p ∨ q → q ∨ p :=
  fun h => match h with
  | .inl hp => Or.inr hp
  | .inr hq => Or.inl hq
theorem ex_falso (p : Prop) : False → p := fun h => False.elim h
theorem mt (p q : Prop) : (p → q) → ¬q → ¬p := fun f nq hp => nq (f hp)
theorem not_not_em (p : Prop) : ¬¬(p ∨ ¬p) :=
  fun h => h (Or.inr (fun hp => h (Or.inl hp)))
theorem not_or (p q : Prop) : ¬(p ∨ q) ↔ ¬p ∧ ¬q :=
  Iff.intro
    (fun h => And.intro (fun hp => h (Or.inl hp)) (fun hq => h (Or.inr hq)))
    (fun h k => match k with
      | .inl hp => And.left h hp
      | .inr hq => And.right h hq)
theorem iff_not_self (p : Prop) : ¬(p ↔ ¬p) :=
  fun h =>
    have np : ¬p := fun hp => h.mp hp hp
    np (h.mpr np)

/-! ### C. Computation and equality -/

theorem two_add_two : 2 + 2 = 4 := rfl
theorem Nat.add_zero (n : Nat) : n + 0 = n := rfl
theorem Eq.symm {A : Sort u} {a b : A} (h : a = b) : b = a :=
  Eq.rec (motive := fun x _ => x = a) rfl h
theorem Eq.trans {A : Sort u} {a b c : A} (h : a = b) (k : b = c) : a = c :=
  Eq.rec (motive := fun x _ => a = x) h k
theorem congrArg {A : Sort u} {B : Sort v} {a b : A} (f : A → B) (h : a = b) : f a = f b :=
  Eq.rec (motive := fun x _ => f a = f x) rfl h
theorem proof_irrel (p : Prop) (h k : p) : h = k := rfl
theorem cast_eq (A : Sort u) (h : A = A) (a : A) : Eq.mp h a = a := rfl

/-! ### D. Induction on numbers -/

theorem Nat.zero_add (n : Nat) : 0 + n = n := by
  induction n with
  | zero => rfl
  | succ k ih => exact congrArg Nat.succ ih
theorem Nat.succ_add (n m : Nat) : Nat.succ n + m = Nat.succ (n + m) := by
  induction m with
  | zero => rfl
  | succ k ih => exact congrArg Nat.succ ih
theorem Nat.add_comm (n m : Nat) : n + m = m + n := by
  induction m with
  | zero => rw [Nat.zero_add, Nat.add_zero]
  | succ k ih => rw [Nat.add_succ, ih, Nat.succ_add]
theorem Nat.add_assoc (n m k : Nat) : n + m + k = n + (m + k) := by
  induction k with
  | zero => rfl
  | succ k ih => exact congrArg Nat.succ ih
theorem Nat.add_right_comm (n m k : Nat) : n + m + k = n + k + m := by
  rw [Nat.add_assoc, Nat.add_comm m k, ← Nat.add_assoc]
theorem Nat.zero_mul (n : Nat) : 0 * n = 0 := by
  induction n with
  | zero => rfl
  | succ k ih => exact ih
theorem Nat.succ_mul (n m : Nat) : Nat.succ n * m = n * m + m := by
  induction m with
  | zero => rfl
  | succ k ih =>
    rw [Nat.mul_succ, ih, Nat.mul_succ, Nat.add_succ, Nat.add_succ, Nat.add_right_comm]
theorem Nat.mul_comm (n m : Nat) : n * m = m * n := by
  induction m with
  | zero => rw [Nat.zero_mul, Nat.mul_zero]
  | succ k ih => rw [Nat.mul_succ, ih, Nat.succ_mul]
theorem Nat.mul_add (k m n : Nat) : k * (m + n) = k * m + k * n := by
  induction n with
  | zero => rfl
  | succ n ih => rw [Nat.add_succ, Nat.mul_succ, ih, Nat.mul_succ, Nat.add_assoc]
theorem Nat.add_mul (m n k : Nat) : (m + n) * k = m * k + n * k := by
  rw [Nat.mul_comm, Nat.mul_add, Nat.mul_comm k m, Nat.mul_comm k n]
def sumTo : Nat → Nat
  | 0 => 0
  | k + 1 => sumTo k + (k + 1)
theorem gauss (n : Nat) : 2 * sumTo n = n * (n + 1) := by
  induction n with
  | zero => rfl
  | succ k ih => rw [sumTo, Nat.mul_add, ih, ← Nat.add_mul, Nat.mul_comm]
def isZero : Nat → Prop
  | 0 => True
  | _ + 1 => False
theorem Nat.zero_ne_one : ¬((0 : Nat) = 1) :=
  fun h => Eq.mp (congrArg isZero h) True.intro
theorem Nat.succ.inj (n m : Nat) (h : Nat.succ n = Nat.succ m) : n = m :=
  congrArg Nat.pred h

/-! ### E. Induction on lists -/

theorem List.append_nil {A : Type} (as : List A) : as ++ [] = as := by
  induction as with
  | nil => rfl
  | cons a as ih => exact congrArg (List.cons a) ih
theorem List.append_assoc {A : Type} (as bs cs : List A) :
    (as ++ bs) ++ cs = as ++ (bs ++ cs) := by
  induction as with
  | nil => rfl
  | cons a as ih => exact congrArg (List.cons a) ih
theorem List.length_append {A : Type} (as bs : List A) :
    (as ++ bs).length = as.length + bs.length := by
  induction as with
  | nil => exact Eq.symm (Nat.zero_add _)
  | cons a as ih =>
    rw [List.cons_append, List.length, ih, List.length, Nat.add_right_comm]
-- Lean's own List.reverse works with an accumulator; this is the slow, obvious one.
def reverse {A : Type} : List A → List A
  | [] => []
  | a :: as => reverse as ++ [a]
theorem reverse_append {A : Type} (as bs : List A) :
    reverse (as ++ bs) = reverse bs ++ reverse as := by
  induction as with
  | nil => exact Eq.symm (List.append_nil _)
  | cons a as ih => rw [List.cons_append, reverse, ih, reverse, List.append_assoc]
theorem reverse_reverse {A : Type} (as : List A) : reverse (reverse as) = as := by
  induction as with
  | nil => rfl
  | cons a as ih => rw [reverse, reverse_append, ih]; rfl
theorem List.map_map {A B C : Type} (g : B → C) (f : A → B) (as : List A) :
    (as.map f).map g = as.map (fun x => g (f x)) := by
  induction as with
  | nil => rfl
  | cons a as ih => exact congrArg (List.cons (g (f a))) ih

/-! ### F. There exists -/

theorem three_works : ∃ n : Nat, n + 2 = 5 := ⟨3, rfl⟩
def Even (n : Nat) : Prop := ∃ k : Nat, n = 2 * k
theorem Even.add (m n : Nat) : Even m → Even n → Even (m + n) :=
  fun ⟨a, ha⟩ ⟨b, hb⟩ => ⟨a + b, by rw [ha, hb, Nat.mul_add]⟩

/-! ### G. The diagonal -/

theorem cantor (A : Type) (f : A → A → Prop) : ¬ ∀ p : A → Prop, ∃ a : A, f a = p :=
  fun onto =>
    let ⟨a, h⟩ := onto (fun x => ¬ f x x)
    have key : f a a = ¬ f a a := congrFun h a
    have no : ¬ f a a := fun y => Eq.mp key y y
    no (Eq.mpr key no)
theorem lawvere (A B : Type) (f : A → A → B) (onto : ∀ s : A → B, ∃ a : A, f a = s)
    (g : B → B) : ∃ x : B, g x = x :=
  let ⟨a, h⟩ := onto (fun x => g (f x x))
  ⟨f a a, Eq.symm (congrFun h a)⟩

/-! ### H. Quotients, and Lean's other two axioms -/

def Agree {A : Sort u} {B : Sort v} (f g : A → B) : Prop := ∀ x : A, f x = g x
def callClass {A : Sort u} {B : Sort v} (q : Quot (@Agree A B)) (x : A) : B :=
  Quot.lift (fun f : A → B => f x) (fun _ _ h => h x) q
theorem funext {A : Sort u} {B : Sort v} {f g : A → B} (h : ∀ x : A, f x = g x) : f = g :=
  congrArg (@callClass A B) (Quot.sound h)

-- A value with a proof about it.  Lean's own is a structure, and its own
-- `Classical.choose` is made from the axiom in the same way.
inductive Subtype {A : Sort u} (p : A → Prop) : Sort (max 1 u)
  | mk (val : A) (property : p val) : Subtype p
def Subtype.val {A : Sort u} {p : A → Prop} (s : Subtype p) : A :=
  match s with
  | .mk val _ => val
theorem Subtype.property {A : Sort u} {p : A → Prop} (s : Subtype p) : p (Subtype.val s) :=
  match s with
  | .mk _ property => property
-- Something with the property p, given only that there is one.
noncomputable def Classical.description {A : Sort u} {p : A → Prop} (h : ∃ x, p x) :
    Subtype p :=
  Classical.choice (match h with | .intro w hw => Nonempty.intro (Subtype.mk w hw))
noncomputable def Classical.choose {A : Sort u} {p : A → Prop} (h : ∃ x, p x) : A :=
  Subtype.val (Classical.description h)
theorem Classical.choose_spec {A : Sort u} {p : A → Prop} (h : ∃ x, p x) :
    p (Classical.choose h) :=
  Subtype.property (Classical.description h)

-- Excluded middle from choice (Diaconescu).
def em.U (p x : Prop) : Prop := x = True ∨ p
def em.V (p x : Prop) : Prop := x = False ∨ p
theorem em.same (p : Prop) (hp : p) : em.U p = em.V p :=
  funext (fun _ => propext ⟨fun _ => Or.inr hp, fun _ => Or.inr hp⟩)
theorem Classical.choose_congr {A : Sort u} {p q : A → Prop} (h : p = q)
    (hp : ∃ x, p x) (hq : ∃ x, q x) : Classical.choose hp = Classical.choose hq := by
  subst h
  rfl
theorem True_ne_False : ¬(True = False) := fun h => Eq.mp h True.intro
theorem Classical.em (p : Prop) : p ∨ ¬p :=
  have exU : ∃ x, em.U p x := ⟨True, Or.inl rfl⟩
  have exV : ∃ x, em.V p x := ⟨False, Or.inl rfl⟩
  match Classical.choose_spec exU, Classical.choose_spec exV with
  | .inr hp, _ => Or.inl hp
  | _, .inr hp => Or.inl hp
  | .inl u, .inl v =>
    Or.inr (fun hp =>
      True_ne_False
        (Eq.trans (Eq.symm u) (Eq.trans (Classical.choose_congr (em.same p hp) exU exV) v)))
theorem not_and (p q : Prop) : ¬(p ∧ q) → ¬p ∨ ¬q :=
  fun h => match Classical.em p with
  | .inl hp => Or.inr (fun hq => h ⟨hp, hq⟩)
  | .inr np => Or.inl np
theorem not_not (p : Prop) : ¬¬p → p :=
  fun h => match Classical.em p with
  | .inl hp => hp
  | .inr np => False.elim (h np)
-- In every pub with somebody in it there is a person such that, if they drink,
-- everybody drinks.
theorem drinker (Person : Type) (somebody : Person) (drinks : Person → Prop) :
    ∃ x : Person, drinks x → ∀ y : Person, drinks y := by
  cases Classical.em (∃ y : Person, ¬ drinks y) with
  | inl h =>
    cases h with
    | intro y sober => exact ⟨y, fun hy => False.elim (sober hy)⟩
  | inr h =>
    refine ⟨somebody, ?_⟩
    intro _ y
    apply not_not
    intro sober
    exact h ⟨y, sober⟩

#print axioms gauss
#print axioms reverse_reverse
#print axioms cantor
#print axioms funext
#print axioms Classical.choose_spec
#print axioms Classical.em
#print axioms drinker
end Ladder
