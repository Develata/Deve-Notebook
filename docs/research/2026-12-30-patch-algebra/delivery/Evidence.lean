import Std

/-! A fixed positive rule book. Resources and facts are already scoped.
Availability is varied without changing either the rules or the question. -/
namespace Sources

structure Rules (R F : Type) where
  free : F → Prop
  input : R → F → Prop
  pair : F → F → F → Prop

variable {R F : Type} {g : Rules R F} {a b : R → Prop} {f : F}

inductive Proof (g : Rules R F) : F → List R → Prop where
  | free : g.free z → Proof g z []
  | input : g.input r z → Proof g z [r]
  | pair : g.pair x y z → Proof g x u → Proof g y v → Proof g z (u ++ v)

def step (g : Rules R F) (a : R → Prop) (d : F → Prop) (z : F) :=
  d z ∨ g.free z ∨ (∃ r, a r ∧ g.input r z) ∨ ∃ x y, g.pair x y z ∧ d x ∧ d y

def round (g : Rules R F) (a : R → Prop) : Nat → F → Prop
  | 0 => fun _ ↦ False
  | n + 1 => step g a (round g a n)

def enough (g : Rules R F) (a : R → Prop) (z : F) :=
  ∃ s, Proof g z s ∧ ∀ r ∈ s, a r

theorem reached {n : Nat} (h : round g a n f) : enough g a f := by
  induction n generalizing f with
  | zero => exact False.elim h
  | succ n ih =>
    rcases h with old | free | ⟨r, ar, rule⟩ | ⟨x, y, rule, lx, ly⟩
    · exact ih old
    · exact ⟨[], .free free, by simp⟩
    · exact ⟨[r], .input rule, by simpa using ar⟩
    · obtain ⟨u, pu, au⟩ := ih lx
      obtain ⟨v, pv, av⟩ := ih ly
      exact ⟨u ++ v, .pair rule pu pv, fun r hr ↦
        (List.mem_append.mp hr).elim (au r) (av r)⟩

theorem later {m n : Nat} (le : m ≤ n) (h : round g a m f) : round g a n f := by
  induction le with
  | refl => exact h
  | step _ ih => exact Or.inl ih

theorem unfoldProof {s : List R} (h : Proof g f s) (haveAll : ∀ r ∈ s, a r) :
    ∃ n, round g a n f := by
  induction h with
  | free rule => exact ⟨1, Or.inr (Or.inl rule)⟩
  | @input r _ rule => exact ⟨1, Or.inr (Or.inr (Or.inl ⟨r, haveAll r (by simp), rule⟩))⟩
  | @pair x y _ _ _ rule _ _ ih jh =>
    obtain ⟨i, hi⟩ := ih (fun r hr ↦ haveAll r (List.mem_append_left _ hr))
    obtain ⟨j, hj⟩ := jh (fun r hr ↦ haveAll r (List.mem_append_right _ hr))
    exact ⟨max i j + 1, Or.inr (Or.inr (Or.inr
      ⟨x, y, rule, later (Nat.le_max_left i j) hi, later (Nat.le_max_right i j) hj⟩))⟩

theorem exactSupport : (∃ n, round g a n f) ↔ enough g a f := by
  constructor
  · rintro ⟨n, h⟩
    exact reached h
  · rintro ⟨s, h, available⟩
    exact unfoldProof h available

theorem least {d : F → Prop} (closed : ∀ z, step g a d z → d z)
    (h : enough g a f) : d f := by
  obtain ⟨n, hn⟩ := exactSupport.mpr h
  clear h
  induction n generalizing f with
  | zero => exact False.elim hn
  | succ n ih =>
    apply closed
    rcases hn with old | free | seed | ⟨x, y, rule, hx, hy⟩
    · exact Or.inl (ih old)
    · exact Or.inr (Or.inl free)
    · exact Or.inr (Or.inr (Or.inl seed))
    · exact Or.inr (Or.inr (Or.inr ⟨x, y, rule, ih hx, ih hy⟩))

abbrev Bag (R : Type) := R → Prop
abbrev Menu (R : Type) := Bag R → Prop

def sub (s t : Bag R) := ∀ r, s r → t r
def fits (m : Menu R) (a : Bag R) := ∃ s, m s ∧ sub s a
def answers (m n : Menu R) := ∀ a, fits m a ↔ fits n a
def anti (m : Menu R) := ∀ s t, m s → m t → sub s t → s = t
def missing (m : Menu R) (a : Bag R) : Menu R :=
  fun u ↦ ∃ s, m s ∧ u = fun r ↦ s r ∧ ¬ a r

variable {m n : Menu R}

theorem residual : fits (missing m a) b ↔ fits m (fun r ↦ a r ∨ b r) := by
  constructor
  · rintro ⟨u, ⟨s, hs, rfl⟩, fill⟩
    refine ⟨s, hs, ?_⟩
    intro r hr
    by_cases ha : a r
    · exact Or.inl ha
    · exact Or.inr (fill r ⟨hr, ha⟩)
  · rintro ⟨s, hs, av⟩
    exact ⟨_, ⟨s, hs, rfl⟩, fun r hr ↦ (av r hr.1).resolve_left hr.2⟩

theorem incremental (h : answers m n) :
    answers (missing (missing m a) b) (missing n (fun r ↦ a r ∨ b r)) := by
  intro c
  rw [residual, residual, residual, h]
  simp only [or_assoc]

theorem trim (sound : ∀ s, n s → m s) (cover : ∀ s, m s → ∃ t, n t ∧ sub t s) :
    answers m n := by
  intro a
  constructor
  · rintro ⟨s, hs, sa⟩
    obtain ⟨t, ht, ts⟩ := cover s hs
    exact ⟨t, ht, fun r hr ↦ sa r (ts r hr)⟩
  · rintro ⟨s, hs, sa⟩
    exact ⟨s, sound s hs, sa⟩

theorem unique (hm : anti m) (hn : anti n) (same : answers m n) : m = n := by
  have inc : ∀ k l : Menu R, anti k → answers k l → ∀ s, k s → l s := by
    intro k l hk eq s hs
    obtain ⟨t, ht, ts⟩ := (eq s).mp ⟨s, hs, fun _ h ↦ h⟩
    obtain ⟨u, hu, ut⟩ := (eq t).mpr ⟨t, ht, fun _ h ↦ h⟩
    have us : u = s := hk u s hu hs (fun r hr ↦ ts r (ut r hr))
    subst u
    have st : s = t := funext fun r ↦ propext ⟨ut r, ts r⟩
    exact st.symm ▸ ht
  exact funext fun s ↦ propext
    ⟨inc m n hm same s, inc n m hn (fun a ↦ (same a).symm) s⟩

def relevant (m : Menu R) (r : R) := ∃ s, m s ∧ s r

theorem needed {s : Bag R} {r : R} (hm : anti m) (hs : m s) (hr : s r) :
    fits m s ∧ ¬ fits m (fun x ↦ s x ∧ x ≠ r) := by
  refine ⟨⟨s, hs, fun _ h ↦ h⟩, ?_⟩
  rintro ⟨t, ht, ts⟩
  have eq : t = s := hm t s ht hs (fun x hx ↦ (ts x hx).1)
  subst t
  exact (ts r hr).2 rfl

theorem suffice (same : ∀ r, relevant m r → (a r ↔ b r)) : fits m a ↔ fits m b := by
  constructor
  · rintro ⟨s, hs, ha⟩
    exact ⟨s, hs, fun r hr ↦ (same r ⟨s, hs, hr⟩).mp (ha r hr)⟩
  · rintro ⟨s, hs, hb⟩
    exact ⟨s, hs, fun r hr ↦ (same r ⟨s, hs, hr⟩).mpr (hb r hr)⟩

theorem stableInventory {i : Bag R} {k l : Menu R} (hk : anti k) (hl : anti l)
    (left : answers k (missing m i)) (right : answers l (missing n i)) :
    k = l ↔ ∀ w : Bag R, fits m (fun r ↦ i r ∨ w r) ↔ fits n (fun r ↦ i r ∨ w r) := by
  constructor
  · rintro rfl w
    exact (residual.symm.trans (left w).symm).trans ((right w).trans residual)
  · intro same
    apply unique hk hl
    intro w
    rw [left, right, residual, residual]
    exact same w

#print axioms needed
#print axioms suffice
#print axioms stableInventory
#print axioms reached
#print axioms later
#print axioms unfoldProof
#print axioms exactSupport
#print axioms least
#print axioms residual
#print axioms incremental
#print axioms trim
#print axioms unique

end Sources
