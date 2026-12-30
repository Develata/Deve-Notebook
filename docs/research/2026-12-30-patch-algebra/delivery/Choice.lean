import Pairs

/-!
A loss is a set of omitted maxima. Each lower, negative literal can be
gained exactly when all its required upper omissions are present.
Inputs with a positive lower literal are kept in the normalized formula.
-/

namespace Choice

open Pairs

variable {V : Type} {step : V → V → Prop} {neg top d t : V → Prop}

def gains (step : V → V → Prop) (neg d : V → Prop) (x : V) :=
  neg x ∧ ∀ y, step x y → d y

def up (step : V → V → Prop) (miss : V → Prop) :=
  ∀ x y, miss x → step x y → miss y

def within (a b : V → Prop) := ∀ x, a x → b x

def liftDrop (step : V → V → Prop) (neg d : V → Prop) (x : V) :=
  d x ∨ gains step neg d x

def screen (f : Expr V) (step : V → V → Prop) (neg t : V → Prop) (x : V) :=
  t x ∧ run (one x) (gains step neg t) f

theorem monoGain (h : within d t) :
    within (gains step neg d) (gains step neg t) :=
  fun _ a ↦ ⟨a.1, fun y hy ↦ h y (a.2 y hy)⟩

theorem legal (maximal : ∀ x y, top x → step x y → False) (sub : within d top) :
    up step (liftDrop step neg d) := by
  intro x y hx hxy
  rcases hx with lost | low
  · exact False.elim (maximal x y (sub x lost) hxy)
  · exact Or.inl (low.2 y hxy)

theorem projected (sep : ∀ x, top x → neg x → False) (sub : within d top) :
    ∀ x, top x ∧ liftDrop step neg d x ↔ d x := by
  intro x
  exact ⟨fun h ↦ h.2.elim id (fun g ↦ (sep x h.1 g.1).elim),
    fun h ↦ ⟨sub x h, Or.inl h⟩⟩

theorem improving {miss : V → Prop}
    (upper : ∀ x y, step x y → top y) (ok : up step miss) :
    within (fun x ↦ miss x ∧ neg x) (gains step neg (fun x ↦ top x ∧ miss x)) :=
  fun x hx ↦ ⟨hx.2, fun y xy ↦ ⟨upper x y xy, ok x y hx.1 xy⟩⟩

theorem proper {miss : V → Prop} (cover : ∀ x, top x ∨ ∃ y, step x y ∧ top y)
    (ok : up step miss) (someLoss : ∃ x, miss x) : ∃ y, top y ∧ miss y := by
  obtain ⟨x, hx⟩ := someLoss
  rcases cover x with last | ⟨y, xy, last⟩
  · exact ⟨x, last, hx⟩
  · exact ⟨y, last, ok x y hx xy⟩

theorem retained (f : Expr V) (h : within d t) (ok : run d (gains step neg d) f) :
    within d (screen f step neg t) := by
  intro x hx
  exact ⟨h x hx, relax f (fun _ _ eq ↦ eq.symm ▸ hx) (monoGain h) ok⟩

theorem fixed (f : Expr V) (lin : linear f) (on : run zero zero f)
    (need : critical f) (stable : within t (screen f step neg t)) :
    run t (gains step neg t) f :=
  joint f lin on need (fun x hx ↦ (stable x hx).2)

/-!
Each occurrence has its own three-event chain, bottom, middle, top.
An active bottom forces the next top. Reachability through the cycle
is supplied explicitly to separate it from the representation of indices.
-/
variable {I : Type} {next : I → I} {a b c : I → Prop}

theorem propagate (chain : ∀ i, (c i → b i) ∧ (b i → a i))
    (edge : ∀ i, ¬ a i ∨ c (next i)) {x : I} (hx : a x) (k : Nat) :
    a (Nat.repeat next k x) := by
  induction k with
  | zero => exact hx
  | succ k ih =>
    exact (chain _).2 ((chain _).1 ((edge _).resolve_left (fun h ↦ h ih)))

theorem identical (chain : ∀ i, (c i → b i) ∧ (b i → a i))
    (edge : ∀ i, ¬ a i ∨ c (next i))
    (cycle : ∀ i j, ∃ k, next (Nat.repeat next k i) = j) (i j : I) :
    a i ↔ c j := by
  constructor
  · intro ai
    obtain ⟨k, rfl⟩ := cycle i j
    exact (edge _).resolve_left (fun h ↦ h (propagate chain edge ai k))
  · intro cj
    obtain ⟨k, rfl⟩ := cycle j i
    exact propagate chain edge ((chain _).2 ((chain _).1 cj)) (k + 1)

#print axioms monoGain
#print axioms legal
#print axioms projected
#print axioms improving
#print axioms proper
#print axioms retained
#print axioms fixed
#print axioms propagate
#print axioms identical

end Choice
