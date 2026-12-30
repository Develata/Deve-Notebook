import Std

namespace UnitTransfer

variable {α : Type} {L : α → α → Prop} {K S : α → Prop}

def Closed (r : α → α → Prop) (s : α → Prop) : Prop :=
  ∀ ⦃x y⦄, s y → r x y → s x

-- All received records whose entire (inclusive) past has been delivered.
def Ready (r : α → α → Prop) (seen : α → Prop) (x : α) : Prop :=
  ∀ y, r y x → seen y

theorem inside (refl : ∀ x, L x x) (x : α) (h : Ready L S x) : S x :=
  h x (refl x)

theorem readyClosed (trans : ∀ {x y z}, L x y → L y z → L x z) :
    Closed L (Ready L S) := by
  intro x y hy xy z zx
  exact hy z (trans zx xy)

theorem greatest (closed : Closed L K) (sub : ∀ x, K x → S x) (x : α) (h : K x) :
    Ready L S x := by
  intro y yx
  exact sub y (closed h yx)

-- A sender walks S in topological order and skips the already acknowledged part K.
def After (s k : α → Prop) (pos : α → Nat) (n : Nat) (x : α) : Prop :=
  k x ∨ (s x ∧ ¬ k x ∧ pos x < n)

variable {pos : α → Nat}

theorem prefixClosed (kept : Closed L K) (sent : Closed L S)
    (order : ∀ {x y}, L x y → pos x ≤ pos y) (n : Nat) : Closed L (After S K pos n) := by
  intro x y hy xy
  rcases hy with old | ⟨atSender, _, earlier⟩
  · exact Or.inl (kept old xy)
  · by_cases haveIt : K x
    · exact Or.inl haveIt
    · exact Or.inr ⟨sent atSender xy, haveIt, Nat.lt_of_le_of_lt (order xy) earlier⟩

theorem available (order : ∀ {x y}, L x y → x ≠ y → pos x < pos y)
    (sent : Closed L S) (x y : α) (sy : S y) (xy : L x y) (ne : x ≠ y) :
    After S K pos (pos y) x := by
  by_cases haveIt : K x
  · exact Or.inl haveIt
  · exact Or.inr ⟨sent sy xy, haveIt, order xy ne⟩

theorem complete (sub : ∀ x, K x → S x) (n : Nat) (endPos : ∀ x, S x → pos x < n)
    (x : α) : After S K pos n x ↔ S x := by
  constructor
  · exact fun h => h.elim (sub x) (fun h => h.1)
  · intro hx
    by_cases haveIt : K x
    · exact Or.inl haveIt
    · exact Or.inr ⟨hx, haveIt, endPos x hx⟩

-- Extension preserves the data past of every old node, including a fork parent.
def Select (r : α → α → Prop) (heads : α → Prop) (x : α) : Prop :=
  ∃ y, heads y ∧ r x y

theorem pinned {D D' : α → α → Prop} {heads : α → Prop}
    (old : ∀ y, heads y → K y)
    (stable : ∀ y, K y → ∀ x, (D' x y ↔ D x y)) (x : α) :
    Select D' heads x ↔ Select D heads x := by
  constructor
  · rintro ⟨y, hy, r⟩
    exact ⟨y, hy, (stable y (old y hy) x).mp r⟩
  · rintro ⟨y, hy, r⟩
    exact ⟨y, hy, (stable y (old y hy) x).mpr r⟩

#print axioms inside
#print axioms readyClosed
#print axioms greatest
#print axioms prefixClosed
#print axioms available
#print axioms complete
#print axioms pinned

end UnitTransfer
