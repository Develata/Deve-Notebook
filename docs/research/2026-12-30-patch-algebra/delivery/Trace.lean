import Std

/-! Sets below contain immutable operation identities, never just rendered characters.
A step records its cumulative prefix and, separately, any deliberate repeat. -/

namespace Trace

abbrev Ids (I : Type) := I → Prop

variable {I : Type}

def add (s g : Ids I) : Ids I := fun x ↦ s x ∨ g x
def overlap (s g : Ids I) : Ids I := fun x ↦ s x ∧ g x
def restore (s t r : Ids I) : Ids I := fun x ↦ (t x ∧ ¬ s x) ∨ r x

def encode (s : Ids I) : List (Ids I) → List (Ids I × Ids I)
  | [] => []
  | g :: gs => (add s g, overlap s g) :: encode (add s g) gs

def decode (s : Ids I) : List (Ids I × Ids I) → List (Ids I)
  | [] => []
  | (t, r) :: rest => restore s t r :: decode t rest

theorem back (s g : Ids I) : restore s (add s g) (overlap s g) = g := by
  funext x
  apply propext
  change (((s x ∨ g x) ∧ ¬ s x) ∨ (s x ∧ g x)) ↔ g x
  constructor
  · exact fun h ↦ h.elim (fun a ↦ a.1.resolve_left a.2) And.right
  · intro gx
    by_cases haveX : s x
    · exact Or.inr ⟨haveX, gx⟩
    · exact Or.inl ⟨Or.inr gx, haveX⟩

theorem roundtrip (s : Ids I) (gs : List (Ids I)) : decode s (encode s gs) = gs := by
  induction gs generalizing s with
  | nil => rfl
  | cons g gs ih => simp only [encode, decode, back, ih]

theorem fresh (s g : Ids I) (disjoint : ∀ x, s x → g x → False) :
    restore s (add s g) (fun _ ↦ False) = g := by
  have h : overlap s g = fun _ ↦ False :=
    funext fun x ↦ propext ⟨fun t ↦ disjoint x t.1 t.2, False.elim⟩
  rw [← h, back]

theorem necessary (s g h : Ids I) (same : add s g = add s h) :
    g = h ↔ overlap s g = overlap s h := by
  constructor
  · exact fun eq ↦ congrArg (overlap s) eq
  · intro eq
    have encodeEq : restore s (add s g) (overlap s g) = restore s (add s h) (overlap s h) :=
      by rw [same, eq]
    simpa only [back] using encodeEq

#print axioms back
#print axioms roundtrip
#print axioms fresh
#print axioms necessary

end Trace
