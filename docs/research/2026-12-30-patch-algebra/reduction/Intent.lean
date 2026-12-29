import Std

/-!
# Targeting an entire intent on a fixed document

The old primary edits and each deletion's targets have already been resolved.
Only full-tip Undo and Redo of named Undo are admitted as continuations.
An old name contributes its current coverage, zero if already cancelled.
-/

namespace IntentView

variable {P K U : Type}

/-- y selects surviving old masks, z selects newly masked full keys. -/
def Off (key : P → K) (hit : U → P → Prop) (y : U → Prop) (z : K → Prop) (p : P) : Prop :=
  z (key p) ∨ ∃ u, y u ∧ hit u p

/-- The insertion must act, and every deletion of this identity must be masked. -/
def Shows (key : P → K) (hit : U → P → Prop) (i : P) (deletes : P → Prop)
    (y : U → Prop) (z : K → Prop) : Prop :=
  ¬ Off key hit y z i ∧ ∀ d, deletes d → Off key hit y z d

/-- The structural hypothesis is local to this character. It also allows
irregular old coverage outside the common-key pairs. -/
theorem recoverable (key : P → K) (hit : U → P → Prop) (i : P) (deletes : P → Prop)
    (past : ∀ d, deletes d → key d = key i → ∀ u, hit u d → hit u i) :
    (∃ y z, Shows key hit i deletes y z) ↔ ∀ d, deletes d → key d ≠ key i :=
  ⟨fun existsView d hd eq ↦ existsView.elim fun _ yz ↦ yz.elim fun z h ↦
    h.1 ((h.2 d hd).elim
      (fun one ↦ Or.inl (show z (key i) from eq ▸ one))
      (fun many ↦ many.elim fun u e ↦ Or.inr ⟨u, e.1, past d hd eq u e.2⟩)),
   fun diff ↦
    ⟨fun _ ↦ False, fun k ↦ ∃ d, deletes d ∧ key d = k,
     fun h ↦ h.elim (fun ds ↦ ds.elim fun d hd ↦ diff d hd.1 hd.2)
       (fun pairs ↦ pairs.elim fun _ e ↦ e.1),
     fun d hd ↦ Or.inl ⟨d, hd, rfl⟩⟩⟩

/-- Option.none is one fresh Undo. The labels of all old items are preserved. -/
def issue (key : P → K) (hit : U → P → Prop) (k : K) : Option U → P → Prop
  | none, p => key p = k
  | some u, p => hit u p

def cancel (hit : U → P → Prop) (which : U → Prop) (u : U) (p : P) : Prop :=
  ¬ which u ∧ hit u p

def addKey (k : K) (y : Option U → Prop) (z : K → Prop) (l : K) : Prop :=
  z l ∨ (y none ∧ l = k)

theorem issueOff (key : P → K) (hit : U → P → Prop) (k : K)
    (y : Option U → Prop) (z : K → Prop) (p : P) :
    Off key (issue key hit k) y z p ↔ Off key hit (fun u ↦ y (some u)) (addKey k y z) p :=
  ⟨fun h ↦ h.elim (fun q ↦ Or.inl (Or.inl q)) fun h' ↦
      h'.elim fun u e ↦
        match u with
        | none => Or.inl (Or.inr e)
        | some v => Or.inr ⟨v, e⟩,
   fun h ↦ h.elim
      (fun left ↦ left.elim Or.inl (fun e ↦ Or.inr ⟨none, e⟩))
      (fun right ↦ right.elim fun u e ↦ Or.inr ⟨some u, e⟩)⟩

theorem cancelOff (key : P → K) (hit : U → P → Prop) (which y : U → Prop)
    (z : K → Prop) (p : P) :
    Off key (cancel hit which) y z p ↔ Off key hit (fun u ↦ y u ∧ ¬ which u) z p :=
  or_congr Iff.rfl (exists_congr fun _ ↦ and_assoc.symm)

/-- Both updates use only substitutions on the old response function. -/
theorem issueShows (key : P → K) (hit : U → P → Prop) (k : K)
    (i : P) (deletes : P → Prop) (y : Option U → Prop) (z : K → Prop) :
    Shows key (issue key hit k) i deletes y z ↔
      Shows key hit i deletes (fun u ↦ y (some u)) (addKey k y z) :=
  and_congr (not_congr (issueOff key hit k y z i))
    (forall_congr' fun d ↦ imp_congr Iff.rfl (issueOff key hit k y z d))

theorem cancelShows (key : P → K) (hit : U → P → Prop) (which : U → Prop)
    (i : P) (deletes : P → Prop) (y : U → Prop) (z : K → Prop) :
    Shows key (cancel hit which) i deletes y z ↔
      Shows key hit i deletes (fun u ↦ y u ∧ ¬ which u) z :=
  and_congr (not_congr (cancelOff key hit which y z i))
    (forall_congr' fun d ↦ imp_congr Iff.rfl (cancelOff key hit which y z d))

#print axioms recoverable
#print axioms issueOff
#print axioms cancelOff
#print axioms issueShows
#print axioms cancelShows

/-- One fixed horizon for every future command. A frozen primary keeps its
already resolved activity. The remaining primaries use ordinary coverage. -/
def FixedShows (key : P → K) (hit : U → P → Prop) (i : P)
    (deletes frozen active : P → Prop) (y : U → Prop) (z : K → Prop) : Prop :=
  (frozen i → active i) ∧ (¬ frozen i → ¬ Off key hit y z i) ∧
  (∀ d, deletes d → frozen d → ¬ active d) ∧
  (∀ d, deletes d → ¬ frozen d → Off key hit y z d)

theorem fixedRecoverable (key : P → K) (hit : U → P → Prop) (i : P)
    (deletes frozen active : P → Prop)
    (past : ∀ d, deletes d → ¬ frozen i → ¬ frozen d → key d = key i →
        ∀ u, hit u d → hit u i) :
    (∃ y z, FixedShows key hit i deletes frozen active y z) ↔
      (frozen i → active i) ∧ (∀ d, deletes d → frozen d → ¬ active d) ∧
      (¬ frozen i → ∀ d, deletes d → ¬ frozen d → key d ≠ key i) := by
  constructor
  · rintro ⟨y, z, hi, free, fixed, cover⟩
    refine ⟨hi, fixed, fun fi ↦ ?_⟩
    let remaining := fun d ↦ deletes d ∧ ¬ frozen d
    have rule := recoverable key hit i remaining
      (fun d hd ↦ past d hd.1 fi hd.2)
    have read : Shows key hit i remaining y z :=
      ⟨free fi, fun d hd ↦ cover d hd.1 hd.2⟩
    exact fun d hd fd ↦ rule.mp ⟨y, z, read⟩ d ⟨hd, fd⟩
  · rintro ⟨hi, fixed, diff⟩
    let keys := fun k ↦ ∃ d, deletes d ∧ ¬ frozen d ∧ key d = k
    refine ⟨fun _ ↦ False, keys, hi, ?_, fixed, fun d hd fd ↦ Or.inl ⟨d, hd, fd, rfl⟩⟩
    rintro fi (⟨d, hd, fd, eq⟩ | ⟨u, no, _⟩)
    · exact diff fi d hd fd eq
    · exact no

#print axioms fixedRecoverable

end IntentView
