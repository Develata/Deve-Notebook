import Std

/-!
Two questions about the atomic review experiment. What can strict
subsets tell us about one whole action? When do data heads identify a
version? No assumption that a slot is independently publishable.
-/

namespace Decision

variable {D E : Type}

/-- One fixed character with old insertion state and old active deletions.
Only pure Undo controls are added, so no old deletion becomes active.
The cover bits have already been resolved on the common data basis. -/
def Visible (insertStillActs : Prop) (active covered : D → Prop) : Prop :=
  insertStillActs ∧ ∀ d, ¬ (active d ∧ ¬ covered d)

theorem coverTest (ok : Prop) (active covered : D → Prop) [DecidablePred covered] :
    Visible ok active covered ↔ ok ∧ ∀ d, active d → covered d :=
  ⟨fun h ↦ ⟨h.1, fun d a ↦
    match dec d with
    | isTrue p => p
    | isFalse q => (h.2 d ⟨a, q⟩).elim⟩,
   fun h ↦ ⟨h.1, fun d m ↦ m.2 (h.2 d m.1)⟩⟩
where
  dec (d : D) : Decidable (covered d) := inferInstance

/-- Each item independently covers one active deletion. There can also
be a blocker outside this plan. -/
def answer (noExtraBlocker : Prop) (take : D → Prop) : Prop :=
  noExtraBlocker ∧ ∀ d, take d

def Strict (take : D → Prop) : Prop := ∃ d, ¬ take d

theorem proper (take : D → Prop) (miss : Strict take) (clear : Prop) :
    ¬ answer clear take :=
  fun yes ↦ miss.elim fun d skipped ↦ skipped (yes.2 d)

/-- The complete visibility truth table on strict subsets does not
determine the whole answer. The observer is restricted to this table,
not the old history, blocker counts, identities or the covers. -/
theorem noStrictOracle
    (predict : ((D → Prop) → Prop) → Prop)
    (only : ∀ f g, (∀ s, Strict s → (f s ↔ g s)) → (predict f ↔ predict g))
    (correct : ∀ c : Prop, predict (answer c) ↔ answer (D := D) c (fun _ ↦ True)) :
    False :=
  let same : predict (answer True) ↔ predict (answer False) :=
    only (answer True) (answer False) fun s m ↦
      ⟨fun h ↦ (proper s m True h).elim, fun h ↦ (proper s m False h).elim⟩
  ((correct False).mp (same.mp ((correct True).mpr ⟨trivial, fun _ ↦ trivial⟩))).1

/-- Data ancestry is a *strict transitive* newer-to-older relation
(including indirect dependencies), not just the direct parent edges.
The order of evidence may extend it. -/
def Closed (r : E → E → Prop) (v : E → Prop) : Prop :=
  ∀ x y, v x → r x y → v y

def Head (r : E → E → Prop) (v : E → Prop) (x : E) : Prop :=
  v x ∧ ∀ y, v y → ¬ r y x

/-- In a finite DAG a search for an ever newer included dependent
terminates. Decidability here is only for that bounded search. -/
theorem reconstruct (r : E → E → Prop) (wf : WellFounded r)
    (tr : ∀ a b c, r a b → r b c → r a c)
    (v : E → Prop) (closed : Closed r v)
    (search : ∀ x, Decidable (∃ y, v y ∧ r y x)) (x : E) :
    v x ↔ ∃ h, Head r v h ∧ (h = x ∨ r h x) :=
  let up := wf.induction (C := fun a ↦ v a → ∃ h, Head r v h ∧ (h = a ∨ r h a))
    x fun a ih ha ↦
      match search a with
      | isFalse no => ⟨a, ⟨ha, fun y hy edge ↦ no ⟨y, hy, edge⟩⟩, Or.inl rfl⟩
      | isTrue yes => yes.elim fun y k ↦
        (ih y k.2 k.1).elim fun h p ↦
          ⟨h, p.1, Or.inr (p.2.elim (fun e ↦ e.symm ▸ k.2) (fun t ↦ tr h y a t k.2))⟩
  ⟨up, fun got ↦ got.elim fun h p ↦
    p.2.elim (fun e ↦ e ▸ p.1.1) (closed h x p.1.1)⟩

/-- A version with a missing evidence ancestor cannot be reconstructed
as the evidence closure of *any* frontier. -/
theorem missing (evidence : E → E → Prop) (v : E → Prop) {x y : E}
    (included : v x) (edge : evidence x y) (absent : ¬ v y) :
    ¬ Closed evidence v :=
  fun closed ↦ absent (closed x y included edge)

/-- Changing the frontier while keeping the wrong closure relation
cannot recover the intended membership, even using nonmaximal heads. -/
theorem noEvidenceFrontier (r : E → E → Prop)
    (tr : ∀ a b c, r a b → r b c → r a c)
    (v : E → Prop) {x y : E} (included : v x) (edge : r x y) (absent : ¬ v y) :
    ¬ ∃ f : E → Prop, ∀ t, v t ↔ ∃ h, f h ∧ (h = t ∨ r h t) :=
  fun plan ↦ plan.elim fun _ mem ↦
    missing r v included edge absent fun a b ha step ↦
      ((mem a).mp ha).elim fun h w ↦
        (mem b).mpr ⟨h, w.1, Or.inr
          (w.2.elim (fun eq ↦ eq.symm ▸ step) (fun t ↦ tr h a b t step))⟩

/-- The identity of every selected datum follows from the data heads,
under the same hypotheses as reconstruction. No extensionality axiom. -/
theorem exactHeads (r : E → E → Prop) (wf : WellFounded r)
    (tr : ∀ a b c, r a b → r b c → r a c)
    (u v : E → Prop) (cu : Closed r u) (cv : Closed r v)
    (su : ∀ x, Decidable (∃ y, u y ∧ r y x))
    (sv : ∀ x, Decidable (∃ y, v y ∧ r y x))
    (heads : ∀ h, Head r u h ↔ Head r v h) (x : E) :
    u x ↔ v x :=
  (reconstruct r wf tr u cu su x).trans
    ((exists_congr fun h ↦ and_congr (heads h) Iff.rfl).trans
      (reconstruct r wf tr v cv sv x).symm)

#print axioms coverTest
#print axioms proper
#print axioms noStrictOracle
#print axioms reconstruct
#print axioms missing
#print axioms noEvidenceFrontier
#print axioms exactHeads

end Decision
