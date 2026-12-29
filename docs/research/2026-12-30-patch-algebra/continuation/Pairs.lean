import Std

/-!
After testing single removals, positive-only inputs are fixed to true. Every
remaining useful variable has exactly one positive leaf. We split dropping a
positive leaf from gaining its negative leaves to prove a joint test.
-/

namespace Pairs

variable {V : Type}

inductive Expr (V : Type) where
  | pos : V → Expr V
  | neg : V → Expr V
  | yes : Expr V
  | both : Expr V → Expr V → Expr V
  | either : Expr V → Expr V → Expr V

def run (drop gain : V → Prop) : Expr V → Prop
  | .pos v => ¬ drop v
  | .neg v => gain v
  | .yes => True
  | .both a b => run drop gain a ∧ run drop gain b
  | .either a b => run drop gain a ∨ run drop gain b

def uses (x : V) : Expr V → Prop
  | .pos v => v = x
  | .neg _ | .yes => False
  | .both a b | .either a b => uses x a ∨ uses x b

def disjoint (a b : Expr V) := ∀ x, uses x a → uses x b → False

def linear : Expr V → Prop
  | .both a b | .either a b => linear a ∧ linear b ∧ disjoint a b
  | _ => True

def zero : V → Prop := fun _ ↦ False
def one (x : V) : V → Prop := fun v ↦ v = x

def critical (e : Expr V) := ∀ x, uses x e → ¬ run (one x) zero e

/-- Weakening positive losses within this subtree and strengthening negative
gains preserves truth. -/
theorem relax {d p e q : V → Prop} (f : Expr V)
    (loss : ∀ x, uses x f → e x → d x) (gain : ∀ x, p x → q x)
    (h : run d p f) : run e q f := by
  induction f with
  | pos x => exact fun z ↦ h (loss x rfl z)
  | neg x => exact gain x h
  | yes => exact trivial
  | both a b ia ib =>
    exact ⟨ia (fun x hx ↦ loss x (Or.inl hx)) h.1, ib (fun x hx ↦ loss x (Or.inr hx)) h.2⟩
  | either a b ia ib =>
    exact Or.imp (ia (fun x hx ↦ loss x (Or.inl hx))) (ib (fun x hx ↦ loss x (Or.inr hx))) h

theorem unaffected {x : V} {e : Expr V} (no : ¬ uses x e) (on : run zero zero e) :
    run (one x) zero e :=
  relax e (fun _ hv eq ↦ no (eq ▸ hv)) (fun _ h ↦ h) on

/-- When the left input originally sufficed, the right input has no positive
leaf. Otherwise that leaf could not have been critical. -/
theorem bypass {a b : Expr V} {d g : V → Prop} (sep : disjoint a b)
    (on : run zero zero a) (need : critical (.either a b))
    (failed : ¬ run d g b) {x : V} (h : run (one x) g b) : False := by
  have none : ∀ v, ¬ uses v b := fun v hv ↦ need v (Or.inr hv)
    (Or.inl (unaffected (fun ha ↦ sep v ha hv) on))
  exact failed (relax b (fun v hv ↦ (none v hv).elim) (fun _ z ↦ z) h)

/-- Single positive losses at the SAME gains suffice for a joint loss. -/
theorem joint {d g : V → Prop} (e : Expr V) (lin : linear e)
    (on : run zero zero e) (need : critical e)
    (checks : ∀ x, d x → run (one x) g e) : run d g e := by
  induction e with
  | pos x => exact fun dx ↦ checks x dx rfl
  | neg _ => exact False.elim on
  | yes => exact trivial
  | both a b ia ib =>
    obtain ⟨la, lb, sep⟩ := lin
    exact ⟨ia la on.1 (fun x hx h ↦ need x (Or.inl hx)
          ⟨h, unaffected (sep x hx) on.2⟩) (fun x dx ↦ (checks x dx).1),
      ib lb on.2 (fun x hx h ↦ need x (Or.inr hx)
          ⟨unaffected (fun ha ↦ sep x ha hx) on.1, h⟩) (fun x dx ↦ (checks x dx).2)⟩
  | either a b ia ib =>
    obtain ⟨la, lb, sep⟩ := lin
    rcases on with left | right
    · by_cases h : run d g b
      · exact Or.inr h
      · exact Or.inl (ia la left (fun x hx ha ↦ need x (Or.inl hx) (Or.inl ha))
          (fun x dx ↦ (checks x dx).elim id fun hb ↦
            (bypass sep left need h hb).elim))
    · by_cases h : run d g a
      · exact Or.inl h
      · have rev : critical (.either b a) := fun x hx p ↦
          need x (Or.symm hx) (Or.symm p)
        exact Or.inr (ib lb right (fun x hx hb ↦ need x (Or.inr hx) (Or.inr hb))
          (fun x dx ↦ (checks x dx).elim
            (fun ha ↦ (bypass (fun i hb ha ↦ sep i ha hb) right rev h ha).elim) id))

theorem retain {d pool : V → Prop} (e : Expr V) (inc : ∀ x, d x → pool x)
    (ok : run d d e) {x : V} (dx : d x) : run (one x) pool e :=
  relax e (fun _ _ eq ↦ eq.symm ▸ dx) inc ok

#print axioms unaffected
#print axioms bypass
#print axioms joint
#print axioms relax
#print axioms retain

end Pairs
