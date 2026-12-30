import Std

/- The decoder takes a set of roots and follows one fixed dependency relation.
   No claim is made about the length of other encodings. -/
namespace UnitHistory

variable {α : Type} {R : α → α → Prop} {X B T : α → Prop}

def Closed (r : α → α → Prop) (s : α → Prop) : Prop :=
  ∀ ⦃x y⦄, s y → r x y → s x

def Down (r : α → α → Prop) (s : α → Prop) (x : α) : Prop :=
  ∃ y, s y ∧ r x y

def Top (r : α → α → Prop) (s : α → Prop) (x : α) : Prop :=
  s x ∧ ∀ y, s y → r x y → y = x

def Extra (r : α → α → Prop) (s b : α → Prop) (x : α) : Prop :=
  Top r s x ∧ ¬ b x

def Join (a b : α → Prop) (x : α) : Prop := a x ∨ b x

theorem climb (refl : ∀ x, R x x) (trans : ∀ {x y z}, R x y → R y z → R x z)
    (rank : α → Nat) (rise : ∀ {x y}, R x y → y ≠ x → rank x < rank y)
    (bound : Nat) (finite : ∀ y, X y → rank y < bound)
    (fuel : Nat) (x : α) (inside : X x) (room : bound ≤ rank x + fuel) :
    Down R (Top R X) x := by
  induction fuel generalizing x with
  | zero =>
    have := finite x inside
    omega
  | succ n ih =>
    by_cases stop : ∀ y, X y → R x y → y = x
    · exact ⟨x, ⟨inside, stop⟩, refl x⟩
    · have more : ∃ y, X y ∧ R x y ∧ y ≠ x := by
        apply Classical.byContradiction
        intro h
        exact stop fun y hy r => by
          apply Classical.byContradiction
          intro ne
          exact h ⟨y, hy, r, ne⟩
      obtain ⟨y, hy, r, ne⟩ := more
      have := rise r ne
      obtain ⟨z, hz, yz⟩ := ih y hy (by omega)
      exact ⟨z, hz, trans r yz⟩

theorem recover (closed : Closed R X) (known : ∀ x, B x → X x)
    (covered : ∀ x, X x → Down R (Top R X) x) (x : α) :
    X x ↔ Down R (Join B (Extra R X B)) x := by
  constructor
  · intro hx
    obtain ⟨m, hm, link⟩ := covered x hx
    by_cases h : B m
    · exact ⟨m, Or.inl h, link⟩
    · exact ⟨m, Or.inr ⟨hm, h⟩, link⟩
  · rintro ⟨y, hy, link⟩
    exact closed (hy.elim (known y) (fun h => h.1.1)) link

theorem necessary (refl : ∀ x, R x x)
    (exactly : ∀ x, X x ↔ Down R (Join B T) x) (x : α) (hx : Extra R X B x) : T x := by
  obtain ⟨m, hm, r⟩ := (exactly x).mp hx.1.1
  have member : X m := (exactly m).mpr ⟨m, hm, refl m⟩
  have eq := hx.1.2 m member r
  subst m
  exact hm.resolve_left hx.2

-- The very same data roots also seed expansion in the larger evidence order.
theorem liftSeeds {L : α → α → Prop} (refl : ∀ x, R x x)
    (trans : ∀ {x y z}, L x y → L y z → L x z) (incl : ∀ {x y}, R x y → L x y)
    (data : ∀ x, X x ↔ Down R T x) (x : α) : Down L X x ↔ Down L T x := by
  constructor
  · rintro ⟨m, hm, r⟩
    obtain ⟨z, hz, s⟩ := (data m).mp hm
    exact ⟨z, hz, trans r (incl s)⟩
  · rintro ⟨m, hm, r⟩
    exact ⟨m, (data m).mpr ⟨m, hm, refl m⟩, r⟩

def Requires (good : (α → Prop) → Prop) (x y : α) : Prop :=
  ∀ v, good v → v y → v x

variable {good : (α → Prop) → Prop}

theorem readOrder (refl : ∀ x, R x x) (closed : ∀ v, good v → Closed R v)
    (single : ∀ y, good (fun x => R x y)) (x y : α) :
    Requires good x y ↔ R x y := by
  constructor
  · intro h
    exact h _ (single y) (refl y)
  · exact fun r v hv hy => closed v hv hy r

theorem sameOwner {β : Type} (owner : β → α)
    (refl : ∀ x, R x x) (anti : ∀ {x y}, R x y → R y x → x = y)
    (closed : ∀ v, good v → Closed R v) (single : ∀ y, good (fun x => R x y))
    (i j : β) : (∀ v, good v → (v (owner i) ↔ v (owner j))) ↔ owner i = owner j := by
  constructor
  · intro h
    apply anti
    · exact (readOrder refl closed single _ _).mp fun v hv => (h v hv).mpr
    · exact (readOrder refl closed single _ _).mp fun v hv => (h v hv).mp
  · intro eq v _
    rw [eq]

-- The surviving blockers all hide one fixed effect. A test may remove any set.
def Hidden (live removed : α → Prop) : Prop :=
  ∃ i, live i ∧ ¬ removed i

theorem distinguish (u v : α → Prop) :
    (∀ removed, Hidden u removed ↔ Hidden v removed) ↔ (∀ i, u i ↔ v i) := by
  have isolate (active : α → Prop) (i : α) :
      Hidden active (fun j => j ≠ i) ↔ active i := by
    constructor
    · rintro ⟨j, hj, keep⟩
      have eq : j = i := Classical.byContradiction keep
      exact eq ▸ hj
    · exact fun h => ⟨i, h, fun ne => ne rfl⟩
  constructor
  · intro h i
    exact (isolate u i).symm.trans ((h _).trans (isolate v i))
  · intro h removed
    constructor
    · rintro ⟨i, hi, keep⟩
      exact ⟨i, (h i).mp hi, keep⟩
    · rintro ⟨i, hi, keep⟩
      exact ⟨i, (h i).mpr hi, keep⟩

#print axioms distinguish
#print axioms climb
#print axioms recover
#print axioms necessary
#print axioms liftSeeds
#print axioms readOrder
#print axioms sameOwner

end UnitHistory
