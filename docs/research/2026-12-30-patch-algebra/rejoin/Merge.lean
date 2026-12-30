import Std

/- For a fixed candidate x, hidden reasons must have a witness that also knows x.
   States are considered only at complete, compatible histories. -/
namespace Approval

def retain (a b f g : Prop) : Prop := (f ∧ g) ∨ (f ∧ ¬b) ∨ (g ∧ ¬a)

-- Necessary and sufficient test for this particular binary join.
theorem criterion {a b f g h : Prop} (l : f → a) (r : g → b) (both : h → a ∨ b) :
    (h ↔ retain a b f g) ↔ ((a ∨ b) ∧ ¬h ↔ (a ∧ ¬f) ∨ (b ∧ ¬g)) := by
  grind [retain]

#print axioms criterion

variable {E : Type} {a b : E → Prop}

def union (u v : E → Prop) : E → Prop := fun y ↦ u y ∨ v y

def later (u w : E → Prop) : Prop := ∃ y, u y ∧ w y

def valid (u : E → Prop) (x : E) (seed : Prop) (w : E → Prop) : Prop :=
  u x ∧ seed ∧ ¬later u w

theorem witness (w : E → Prop) :
    later (union a b) w ↔ later a w ∨ later b w :=
  ⟨fun ⟨y, h, wy⟩ ↦ h.elim (fun hy ↦ .inl ⟨y, hy, wy⟩) (fun hy ↦ .inr ⟨y, hy, wy⟩),
   fun h ↦ h.elim (fun ⟨y, hy, wy⟩ ↦ ⟨y, .inl hy, wy⟩)
    (fun ⟨y, hy, wy⟩ ↦ ⟨y, .inr hy, wy⟩)⟩

#print axioms witness

theorem cutExact (x : E) (seed : Prop) (w : E → Prop)
    (ha : later a w → a x) (hb : later b w → b x) :
    valid (union a b) x seed w ↔ retain (a x) (b x) (valid a x seed w) (valid b x seed w) := by
  have eq := witness (a := a) (b := b) w
  grind [valid, union, retain]

#print axioms cutExact

variable {lt : E → E → Prop}

def Closed (r : E → E → Prop) (u : E → Prop) : Prop := ∀ {x y}, r x y → u y → u x

theorem closedUnion (ha : Closed lt a) (hb : Closed lt b) : Closed lt (union a b) :=
  fun h hy ↦ hy.elim (fun ay ↦ .inl (ha h ay)) (fun by' ↦ .inr (hb h by'))

-- All labels denote complete decisions. No prefix of a grouped decision is labelled.
structure Labels (α : Type) where
  keep : α → Prop
  refuse : α → Prop
  release : α → Prop

variable (t : Labels E)

def votes (x : E) : Prop := t.keep x ∨ t.refuse x

def front (r : E → E → Prop) (u : E → Prop) (x : E) : Prop :=
  valid u x (votes t x) (fun y ↦ r x y ∧ votes t y)

def eligible (r : E → E → Prop) (u : E → Prop) (x : E) : Prop :=
  valid u x (t.release x ∧ t.keep x) (fun y ↦ r x y ∧ t.refuse y)

def released (u : E → Prop) (x : E) : Prop := u x ∧ t.release x

theorem frontExact (ha : Closed lt a) (hb : Closed lt b) (x : E) :
    front t lt (union a b) x ↔
      retain (a x) (b x) (front t lt a x) (front t lt b x) :=
  cutExact x _ _ (fun ⟨_, ay, xy, _⟩ ↦ ha xy ay) (fun ⟨_, by', xy, _⟩ ↦ hb xy by')

#print axioms closedUnion
#print axioms frontExact

theorem eligibleExact (ha : Closed lt a) (hb : Closed lt b) (x : E) :
    eligible t lt (union a b) x ↔
      retain (a x) (b x) (eligible t lt a x) (eligible t lt b x) :=
  cutExact x _ _ (fun ⟨_, ay, xy, _⟩ ↦ ha xy ay) (fun ⟨_, by', xy, _⟩ ↦ hb xy by')

theorem releaseExact (x : E) :
    released t (union a b) x ↔ released t a x ∨ released t b x := by
  grind [released, union]

def blocked (r : E → E → Prop) (u : E → Prop) (x : E) : Prop :=
  released t u x ∧ ¬eligible t r u x

theorem blockedExact (ha : Closed lt a) (hb : Closed lt b) (x : E) :
    blocked t lt (union a b) x ↔ blocked t lt a x ∨ blocked t lt b x := by
  have eq := eligibleExact (lt := lt) (a := a) (b := b) t ha hb x
  grind [blocked, released, union, retain, eligible, valid]

#print axioms eligibleExact
#print axioms releaseExact
#print axioms blockedExact

theorem assoc {x y z f g h : Prop} (fx : f → x) (gy : g → y) (hz : h → z) :
    retain (x ∨ y) z (retain x y f g) h ↔ retain x (y ∨ z) f (retain y z g h) := by
  grind [retain]

theorem comm {x y f g : Prop} : retain x y f g ↔ retain y x g f := by
  grind [retain]

theorem idem {x f : Prop} : retain x x f f ↔ f := by
  grind [retain]

#print axioms assoc
#print axioms comm
#print axioms idem

-- A single refusing receipt sees a chosen subset of otherwise concurrent approvals.
-- This only derives what the answers encode, not existence of a history for each subset.
theorem seesSubset {I : Type} {z : I → E} {r : E} (chosen : I → Prop)
    (old : ∀ i, a (z i)) (yes : ∀ i, t.keep (z i)) (cause : ∀ i, t.release (z i))
    (present : a r) (only : ∀ y, a y → (t.refuse y ↔ y = r))
    (cut : ∀ i, lt (z i) r ↔ chosen i) (i : I) :
    eligible t lt a (z i) ↔ ¬chosen i :=
  ⟨fun h sel ↦ h.2.2 ⟨r, present, (cut i).mpr sel, (only r present).mpr rfl⟩,
   fun h ↦ ⟨old i, ⟨cause i, yes i⟩,
    fun ⟨y, ay, zy, no⟩ ↦ h ((cut i).mp ((only y ay).mp no ▸ zy))⟩⟩

#print axioms seesSubset

-- The receiver may know decisions which z does not. For each fixed x, append z
-- to a compatible cut. w z can displace x only if z actually depends on x.
theorem appendExact (x z : E) (seed : Prop) (w : E → Prop)
    (fresh : ¬a z) (ha : later a w → a x) (strict : x = z → ¬w z) :
    valid (union a (fun y ↦ y = z)) x seed w ↔
    (valid a x seed w ∧ ¬w z) ∨ (x = z ∧ seed) := by
  have eq := witness (a := a) (b := fun y ↦ y = z) w
  have one : later (fun y ↦ y = z) w ↔ w z :=
    ⟨fun ⟨_, e, h⟩ ↦ e ▸ h, fun h ↦ ⟨z, rfl, h⟩⟩
  grind [valid, union]

#print axioms appendExact

end Approval
