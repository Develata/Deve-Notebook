import Std

/-!
One visible character. The insertion has a different intent key from every deletion
of this character. A test chooses a surviving upper set of edits and old Undo names.
The name space and order are fixed. A deletion mark is a target, not a coordinate.
-/

namespace Narrow

variable {V U : Type} {le : V → V → Prop}

def Upper (le : V → V → Prop) (s : V → Prop) : Prop :=
  ∀ x y, le x y → s x → s y

def Covered (hit : U → V → Prop) (y : U → Prop) (d : V) : Prop :=
  ∃ u, y u ∧ hit u d

structure Model (le : V → V → Prop) (U : Type) where
  deletes : V → Prop
  maximal : V → Prop
  insertion : U → Prop
  hit : U → V → Prop
  member : ∀ d, maximal d → deletes d
  above : ∀ d, deletes d → ∃ e, maximal e ∧ le d e
  unique : ∀ d e, maximal d → maximal e → le d e → d = e
  closed : ∀ u d e, le d e → hit u e → hit u d
  apart : ∀ u d, deletes d → hit u d → ¬ insertion u

def Page (m : Model le U) (s : V → Prop) (y : U → Prop) : Prop :=
  (∀ u, y u → ¬ m.insertion u) ∧ ∀ d, m.deletes d → s d → Covered m.hit y d

def Same (m n : Model le U) : Prop :=
  (∀ u, m.insertion u ↔ n.insertion u) ∧ (∀ d, m.maximal d ↔ n.maximal d) ∧
    ∀ d, m.maximal d → ∀ u, m.hit u d ↔ n.hit u d

theorem trim (m : Model le U) {s : V → Prop} (up : Upper le s) (y : U → Prop) :
    Page m s y ↔ (∀ u, y u → ¬ m.insertion u) ∧
      ∀ d, m.maximal d → s d → Covered m.hit y d :=
  ⟨fun h ↦ ⟨h.1, fun d hd ↦ h.2 d (m.member d hd)⟩, fun h ↦
    ⟨h.1, fun d hd sd ↦ (m.above d hd).elim fun e he ↦
      (h.2 e he.1 (up d e he.2 sd)).elim fun u hu ↦
        ⟨u, hu.1, m.closed u d e he.2 hu.2⟩⟩⟩

theorem isolate (refl : ∀ x, le x x) (trans : ∀ x y z, le x y → le y z → le x z)
    (m : Model le U) (d : V) (hd : m.maximal d) (u : U) :
    Page m (le d) (fun v ↦ v = u) ↔ m.hit u d := by
  rw [trim m (fun x y e dx ↦ trans d x y dx e)]
  constructor
  · intro h
    obtain ⟨w, rfl, hw⟩ := h.2 d hd (refl d)
    exact hw
  · intro hu
    refine ⟨fun v eq ↦ ?_, fun e he de ↦ ?_⟩
    · subst v
      exact m.apart u d (m.member d hd) hu
    · obtain rfl := m.unique d e hd he de
      exact ⟨u, rfl, hu⟩

def EqualPages (m n : Model le U) : Prop :=
  ∀ s, Upper le s → ∀ y, Page m s y ↔ Page n s y

theorem findAbove (refl : ∀ x, le x x) (trans : ∀ x y z, le x y → le y z → le x z)
    {m n : Model le U} (eq : EqualPages m n) (d : V) (hd : m.maximal d) :
    ∃ e, n.maximal e ∧ le d e := by
  apply Classical.byContradiction
  intro absent
  have up : Upper le (le d) := fun x y h k ↦ trans d x y k h
  have ok : Page n (le d) (fun _ ↦ False) :=
    (trim n up _).mpr ⟨fun _ h ↦ h.elim, fun e he de ↦ (absent ⟨e, he, de⟩).elim⟩
  obtain ⟨_, no, _⟩ := ((eq _ up _).mpr ok).2 d (m.member d hd) (refl d)
  exact no

theorem exactRows (refl : ∀ x, le x x) (trans : ∀ x y z, le x y → le y z → le x z)
    (antisym : ∀ x y, le x y → le y x → x = y) (m n : Model le U) :
    EqualPages m n ↔ Same m n := by
  have transfer : ∀ a b : Model le U, EqualPages a b → ∀ d, a.maximal d → b.maximal d := by
    intro a b eq d hd
    obtain ⟨e, he, de⟩ := findAbove refl trans eq d hd
    have rev : EqualPages b a := fun s up y ↦ (eq s up y).symm
    obtain ⟨f, hf, ef⟩ := findAbove refl trans rev e he
    obtain rfl := a.unique d f hd hf (trans d e f de ef)
    obtain rfl := antisym d e de ef
    exact he
  have ins : ∀ a b : Model le U, EqualPages a b → ∀ u, a.insertion u → b.insertion u := by
    intro a b eq u hu
    apply Classical.byContradiction
    intro no
    have ok : Page b (fun _ ↦ False) (fun v ↦ v = u) :=
      ⟨fun v h ↦ h.symm ▸ no, fun _ _ h ↦ h.elim⟩
    exact ((eq _ (fun _ _ _ h ↦ h) _).mpr ok).1 u rfl hu
  constructor
  · intro eq
    have rev : EqualPages n m := fun s up y ↦ (eq s up y).symm
    refine ⟨fun u ↦ ⟨ins m n eq u, ins n m rev u⟩,
      fun d ↦ ⟨transfer m n eq d, transfer n m rev d⟩, fun d hd u ↦ ?_⟩
    exact (isolate refl trans m d hd u).symm.trans
      ((eq _ (fun x y e dx ↦ trans d x y dx e) _).trans
        (isolate refl trans n d (transfer m n eq d hd) u))
  · rintro ⟨i, k, labels⟩ s up y
    rw [trim m up, trim n up]
    constructor
    · intro h
      refine ⟨fun u z p ↦ h.1 u z ((i u).mpr p), fun d hd sd ↦ ?_⟩
      have q := (k d).mpr hd
      obtain ⟨u, z, hit⟩ := h.2 d q sd
      exact ⟨u, z, (labels d q u).mp hit⟩
    · intro h
      refine ⟨fun u z p ↦ h.1 u z ((i u).mp p), fun d hd sd ↦ ?_⟩
      obtain ⟨u, z, hit⟩ := h.2 d ((k d).mp hd) sd
      exact ⟨u, z, (labels d hd u).mpr hit⟩

#print axioms trim
#print axioms isolate
#print axioms findAbove
#print axioms exactRows

end Narrow
