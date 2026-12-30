import Std

/-!
# Control-only extensions of a frozen text history

A list runs from older to newer. Reverse evaluation reads the tail first.
Rules on signatures, admission, stable IDs and valid target ages are external.
-/

namespace PatchBoundary

variable {ι O : Type}

/-- A set of event names receiving at least one effective cancellation. -/
abbrev Mask (ι : Type) := ι → Prop

/-- An event with fixed targets. An undo can point to frozen primary IDs. -/
structure Control (ι : Type) where
  name : ι
  targets : Mask ι

/-- An effective control contributes its targets, regardless of other senders. -/
def step (c : Control ι) (m : Mask ι) : Mask ι :=
  fun i ↦ m i ∨ (¬ m c.name ∧ c.targets i)

/-- The net set of targets marked by a suffix, including its internal names. -/
def blocked (cs : List (Control ι)) : Mask ι := cs.foldr step (fun _ ↦ False)

/-- Project an old history using an external set of cancellations. -/
def response (old : List (Control ι)) (read : Mask ι → O) (m : Mask ι) : O :=
  read (old.foldr step m)

/-- Splitting evaluation at the old/future cut commutes with any fixed readout. -/
theorem cut (old future : List (Control ι)) (read : Mask ι → O) :
    read (blocked (old ++ future)) = response old read (blocked future) :=
  congrArg read List.foldr_append

/-- Realize a mask in one abstract control. The empty mask can also use an empty list. -/
theorem realizeSingle (r : ι) (m : Mask ι) (i : ι) :
    blocked [⟨r, m⟩] i ↔ m i :=
  ⟨fun p ↦ p.elim False.elim And.right, fun h ↦ Or.inr ⟨id, h⟩⟩

/-- A redo naming just one event. -/
def single (r u : ι) : Control ι := ⟨r, fun i ↦ i = u⟩

/-- An effective matching redo neutralizes a fresh undo on all older names. -/
theorem cancel (u : Control ι) (r i : ι) (later : Mask ι) (live : ¬ later r)
    (other : i ≠ u.name) :
    step u (step (single r u.name) later) i ↔ later i :=
  let hit : step (single r u.name) later u.name := Or.inr ⟨live, rfl⟩
  ⟨fun h ↦ h.elim (fun g ↦ g.elim id (fun p ↦ (other p.2).elim))
      (fun p ↦ (p.1 hit).elim),
    fun h ↦ Or.inl (Or.inl h)⟩

/-- Two masks agree on the specified old interface. -/
def Agree (s m n : Mask ι) : Prop := ∀ i, s i → (m i ↔ n i)

/-- A response observes only the old names. -/
def Scoped (old : Mask ι) (f : Mask ι → O) : Prop :=
  ∀ m n, Agree old m n → f m = f n

/-- Only named controls can read the accumulated marks. -/
theorem stepScoped {old m n : Mask ι} (c : Control ι) (hc : old c.name)
    (same : Agree old m n) : Agree old (step c m) (step c n) :=
  fun i hi ↦ or_congr (same i hi) (and_congr (not_congr (same _ hc)) Iff.rfl)

/-- A readout scoped to old names remains scoped after replay of old controls. -/
theorem responseScoped {old : Mask ι} {read : Mask ι → O} (hr : Scoped old read)
    (cs : List (Control ι)) (named : ∀ c ∈ cs, old c.name) : Scoped old (response cs read) :=
  let pull : ∀ l : List (Control ι), (∀ c ∈ l, old c.name) →
      ∀ m n, Agree old m n → Agree old (l.foldr step m) (l.foldr step n) :=
    fun l ↦ List.recOn (motive := fun (t : List (Control ι)) ↦
        (∀ c ∈ t, old c.name) →
        ∀ m n, Agree old m n → Agree old (t.foldr step m) (t.foldr step n))
      l (fun _ _ _ h ↦ h)
      (fun c _ ih names m n h ↦
        stepScoped c (names c (List.mem_cons.mpr (Or.inl rfl)))
          (ih (fun d hd ↦ names d (List.mem_cons.mpr (Or.inr hd))) m n h))
  fun m n h ↦ hr _ _ (pull cs named m n h)

/-- Testing every subset of addressable old names exactly tests all allowed suffixes.
Soundness restricts their old targets. Completeness realizes each test on that boundary. -/
theorem probes (old names : Mask ι) (ok : List (Control ι) → Prop)
    (f g : Mask ι → O) (sf : Scoped old f) (sg : Scoped old g)
    (sound : ∀ cs, ok cs → ∀ i, old i → blocked cs i → names i)
    (realize : ∀ m : Mask ι, (∀ i, m i → names i) →
      ∃ cs, ok cs ∧ Agree old (blocked cs) m) :
    (∀ cs, ok cs → f (blocked cs) = g (blocked cs)) ↔
    (∀ m : Mask ι, (∀ i, m i → names i) → f m = g m) :=
  ⟨fun h m hm ↦
    (realize m hm).elim fun cs p ↦
      (sf _ _ p.2).symm.trans ((h cs p.1).trans (sg _ _ p.2)),
   fun h cs hok ↦
    let m : Mask ι := fun i ↦ blocked cs i ∧ names i
    let eqv : Agree old (blocked cs) m :=
      fun i hi ↦ ⟨fun hb ↦ ⟨hb, sound cs hok i hi hb⟩, And.left⟩
    (sf _ _ eqv).trans ((h m (fun _ p ↦ p.2)).trans (sg _ _ eqv).symm)⟩

#print axioms cut
#print axioms realizeSingle
#print axioms cancel
#print axioms responseScoped
#print axioms probes

end PatchBoundary
