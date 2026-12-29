import Std

/-!
# Small separating queries for labelled text

A list denotes the set of its members. Repetition only costs extra length.
Identity observations consist of unary presence and ordered co-presence of pairs.
-/

namespace PatchWitness

variable {ι C : Type} {k b : Nat}

/-- A gate has a family of positive witnesses and a family of forbidden sets. -/
structure Gate (ι : Type) (k b : Nat) where
  yes : List ι → Prop
  no : List ι → Prop
  smallYes : ∀ p, yes p → p.length ≤ k
  smallNo : ∀ p, no p → p.length ≤ b

/-- At least one positive witness fits, and no forbidden set fits. -/
def Shows (g : Gate ι k b) (s : List ι) : Prop :=
  (∃ p, g.yes p ∧ p ⊆ s) ∧ (∀ n, g.no n → n ⊆ s → False)

/-- Restrict the switches while retaining one positive witness. -/
theorem retain {g : Gate ι k b} {s p t : List ι} (hs : Shows g s)
    (hp : g.yes p) (hpt : p ⊆ t) (hts : t ⊆ s) : Shows g t :=
  ⟨⟨p, hp, hpt⟩, fun n hn hnt ↦ hs.2 n hn (List.Subset.trans hnt hts)⟩

/-- A failure of pointwise inclusion has a witness of length at most k + b. -/
theorem extend {g h : Gate ι k b}
    (small : ∀ t : List ι, t.length ≤ k + b → Shows g t → Shows h t)
    (s : List ι) (hs : Shows g s) : Shows h s :=
  hs.1.elim fun p hps ↦
    let kp := g.smallYes p hps.1
    let atP := small p (Nat.le_trans kp (Nat.le_add_right k b))
      (retain hs hps.1 (List.Subset.refl p) hps.2)
    ⟨atP.1.elim fun q pq ↦ ⟨q, pq.1, List.Subset.trans pq.2 hps.2⟩,
      fun n hn hns ↦
        let size : (p ++ n).length ≤ k + b :=
          List.length_append ▸ Nat.add_le_add kp (h.smallNo n hn)
        let down := List.append_subset.mpr ⟨hps.2, hns⟩
        let atPN := small (p ++ n) size (retain hs hps.1 (List.subset_append_left p n) down)
        atPN.2 n hn (List.subset_append_right p n)⟩

/-- The order is fixed across masks. Word applications assume it is a strict total order. -/
structure View (ι C : Type) (k b : Nat) where
  gate : C → Gate ι k b
  earlier : C → C → Prop

/-- One direction of comparison of the unary and binary observations. -/
def Includes (v w : View ι C k b) (s : List ι) : Prop :=
  (∀ x, Shows (v.gate x) s → Shows (w.gate x) s) ∧
  (∀ x y, Shows (v.gate x) s → Shows (v.gate y) s → v.earlier x y → w.earlier x y)

/-- Two positive witnesses suffice to test every observable order comparison. -/
theorem liftView {v w : View ι C k b}
    (small : ∀ t : List ι, t.length ≤ max (k + b) (k + k) → Includes v w t)
    (s : List ι) : Includes v w s :=
  ⟨fun x ↦ extend (fun t ht ↦ (small t (Nat.le_trans ht (Nat.le_max_left _ _))).1 x) s,
   fun x y hx hy hxy ↦
     hx.1.elim fun p hp ↦
     hy.1.elim fun q hq ↦
       let size : (p ++ q).length ≤ k + k :=
         List.length_append ▸ Nat.add_le_add ((v.gate x).smallYes p hp.1)
           ((v.gate y).smallYes q hq.1)
       let down := List.append_subset.mpr ⟨hp.2, hq.2⟩
       (small (p ++ q) (Nat.le_trans size (Nat.le_max_right _ _))).2 x y
         (retain hx hp.1 (List.subset_append_left p q) down)
         (retain hy hq.1 (List.subset_append_right p q) down) hxy⟩

/-- Agreement on small inputs is equivalent to agreement on all inputs. -/
theorem smallTests (v w : View ι C k b) :
    (∀ t : List ι, t.length ≤ max (k + b) (k + k) → Includes v w t ∧ Includes w v t) ↔
    (∀ s, Includes v w s ∧ Includes w v s) :=
  ⟨fun h s ↦ ⟨liftView (fun t ht ↦ (h t ht).1) s, liftView (fun t ht ↦ (h t ht).2) s⟩,
    fun h s _ ↦ h s⟩

/-- If the union covers a list of facts, one chosen head per fact is enough. -/
theorem selectHeads (past : ι → List ι) (s p : List ι) :
    p ⊆ s.flatMap past →
      ∃ t : List ι, t ⊆ s ∧ t.length ≤ p.length ∧ p ⊆ t.flatMap past :=
  List.recOn (motive := fun (q : List ι) ↦ q ⊆ s.flatMap past →
      ∃ t : List ι, t ⊆ s ∧ t.length ≤ q.length ∧ q ⊆ t.flatMap past)
    p (fun _ ↦ ⟨[], List.nil_subset _, Nat.le_refl _, List.nil_subset _⟩)
    (fun _ _ ih h ↦
      let step := List.cons_subset.mp h
      (List.mem_flatMap.mp step.1).elim fun i hi ↦
      (ih step.2).elim fun u hu ↦
        ⟨i :: u, List.cons_subset.mpr ⟨hi.1, hu.1⟩, Nat.succ_le_succ hu.2.1,
          List.cons_subset.mpr
            ⟨List.mem_append.mpr (Or.inl hi.2),
              List.Subset.trans hu.2.2 (List.subset_append_right _ _)⟩⟩)

/-- View membership only depends on the union of the selected pasts. -/
theorem flatMono (past : ι → List ι) {t s : List ι} (ht : t ⊆ s) :
    t.flatMap past ⊆ s.flatMap past :=
  fun _ h ↦ (List.mem_flatMap.mp h).elim fun i hi ↦
    List.mem_flatMap.mpr ⟨i, ht hi.1, hi.2⟩

/-- A bounded family pulled back to lists of heads. -/
def pullFamily (past : ι → List ι) (m : Nat) (f : List ι → Prop) (u : List ι) : Prop :=
  u.length ≤ m ∧ ∃ p, f p ∧ p ⊆ u.flatMap past

/-- Pullback through a union does not increase either witness width. -/
def onHeads (past : ι → List ι) (g : Gate ι k b) : Gate ι k b where
  yes := pullFamily past k g.yes
  no := pullFamily past b g.no
  smallYes := fun _ h ↦ h.1
  smallNo := fun _ h ↦ h.1

/-- Evaluate either on the union or on a set of heads giving that union. -/
theorem showsHeads (past : ι → List ι) (g : Gate ι k b) (s : List ι) :
    Shows g (s.flatMap past) ↔ Shows (onHeads past g) s :=
  ⟨fun h ↦
    ⟨h.1.elim fun p hp ↦
      (selectHeads past s p hp.2).elim fun t ht ↦
        ⟨t, ⟨Nat.le_trans ht.2.1 (g.smallYes p hp.1), p, hp.1, ht.2.2⟩, ht.1⟩,
      fun _ hn sub ↦ hn.2.elim fun n hns ↦
        h.2 n hns.1 (List.Subset.trans hns.2 (flatMono past sub))⟩,
   fun h ↦
    ⟨h.1.elim fun _ ht ↦ ht.1.2.elim fun p hp ↦
      ⟨p, hp.1, List.Subset.trans hp.2 (flatMono past ht.2)⟩,
      fun n hn sub ↦ (selectHeads past s n sub).elim fun t ht ↦
        h.2 t ⟨Nat.le_trans ht.2.1 (g.smallNo n hn), n, hn, ht.2.2⟩ ht.1⟩⟩

/-- Replace queries by generators, without changing the reading order. -/
def headView (past : ι → List ι) (v : View ι C k b) : View ι C k b :=
  ⟨fun c ↦ onHeads past (v.gate c), v.earlier⟩

/-- Both kinds of observation transfer along the same union. -/
theorem includesHeads (past : ι → List ι) (v w : View ι C k b) (s : List ι) :
    Includes v w (s.flatMap past) ↔ Includes (headView past v) (headView past w) s :=
  let ev := fun x ↦ showsHeads past (v.gate x) s
  let ew := fun x ↦ showsHeads past (w.gate x) s
  ⟨fun h ↦
    ⟨fun x hx ↦ (ew x).mp (h.1 x ((ev x).mpr hx)),
     fun x y hx hy ↦ h.2 x y ((ev x).mpr hx) ((ev y).mpr hy)⟩,
   fun h ↦
    ⟨fun x hx ↦ (ew x).mpr (h.1 x ((ev x).mp hx)),
     fun x y hx hy ↦ h.2 x y ((ev x).mp hx) ((ev y).mp hy)⟩⟩

/-- Test all unions by testing only unions with few generators. -/
theorem smallFrontiers (past : ι → List ι) (v w : View ι C k b) :
    (∀ s : List ι, s.length ≤ max (k + b) (k + k) →
      Includes v w (s.flatMap past) ∧ Includes w v (s.flatMap past)) ↔
    (∀ s : List ι, Includes v w (s.flatMap past) ∧ Includes w v (s.flatMap past)) :=
  let eqv := fun s ↦ and_congr (includesHeads past v w s) (includesHeads past w v s)
  ⟨fun h s ↦ (eqv s).mpr
    ((smallTests (headView past v) (headView past w)).mp
      (fun t ht ↦ (eqv t).mp (h t ht)) s),
    fun h s _ ↦ h s⟩

#print axioms smallFrontiers
#print axioms selectHeads
#print axioms showsHeads
#print axioms extend
#print axioms liftView
#print axioms smallTests

end PatchWitness
