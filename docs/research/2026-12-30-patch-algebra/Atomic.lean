import Std

/-!
# Selective redo after one atomic undo

A version contains whole events. Inside one event the address of a selected
item determines which subsequent redo can reach it. No assumption of a
total order, character layout, transport, permission or storage format.
-/

namespace AtomicUndo

variable {Item Query Slot Name : Type}

/-- Can every required selection be returned as a union of address fibres? -/
def Realizes (want : Query → Item → Prop) (slot : Item → Slot) : Prop :=
  ∀ q, ∃ take : Slot → Prop, ∀ x, want q x ↔ take (slot x)

/-- Equal columns of the table of future redo queries. -/
def Together (want : Query → Item → Prop) (x y : Item) : Prop :=
  ∀ q, want q x ↔ want q y

/-- A slot can never straddle a required distinction. Conversely the
existential image of a query on the slot set realizes it if this test holds. -/
theorem slots (want : Query → Item → Prop) (slot : Item → Slot) :
    Realizes want slot ↔ ∀ x y, slot x = slot y → Together want x y :=
  ⟨fun works x y eq q ↦
    (works q).elim fun take ok ↦
      (ok x).trans ((iff_of_eq (congrArg take eq)).trans (ok y).symm),
    fun same q ↦
      ⟨fun a ↦ ∃ y, slot y = a ∧ want q y, fun x ↦
        ⟨fun hx ↦ ⟨x, rfl, hx⟩, fun h ↦
          h.elim fun y p ↦ (same y x p.1 q).mp p.2⟩⟩⟩

/-- A control can point at a primary or an older control. At this boundary
the effects of the undo items are already resolved. -/
def marks (prior : Name → Prop) (effect : Item → Name → Prop)
    (redone : Item → Prop) (i : Name) : Prop :=
  prior i ∨ ∃ x, ¬ redone x ∧ effect x i

/-- Replaying by slot or directly by item yields the same marks on old names. -/
theorem exactMarks {want : Query → Item → Prop} {slot : Item → Slot}
    (works : Realizes want slot) (q : Query) :
    ∃ take : Slot → Prop, ∀ (prior : Name → Prop) (effect : Item → Name → Prop) i,
      marks prior effect (want q) i ↔ marks prior effect (fun x ↦ take (slot x)) i :=
  (works q).elim fun take ok ↦
    ⟨take, fun _ _ _ ↦
      or_congr Iff.rfl (exists_congr fun x ↦ and_congr (not_congr (ok x)) Iff.rfl)⟩

/-- No shared blocker is dropped when the entire new group is redone. -/
theorem restore (prior : Name → Prop) (effect : Item → Name → Prop) (i : Name) :
    marks prior effect (fun _ ↦ True) i ↔ prior i :=
  ⟨fun h ↦ h.elim id (fun e ↦ e.elim fun _ p ↦ (p.1 trivial).elim), Or.inl⟩

/-- An edge c → t means c suppresses t. Newer events precede older ones
in this relation. A finite acyclic graph satisfies the hypothesis. -/
def Solves (edge : Name → Name → Prop) (live : Name → Prop) : Prop :=
  ∀ t, live t ↔ ∀ c, edge c t → ¬ live c

theorem evaluation {edge : Name → Name → Prop} (wf : WellFounded edge) :
    ∃ live, Solves edge live :=
  let f : ∀ t, (∀ c, edge c t → Prop) → Prop := fun _ recLive ↦
    ∀ c, ∀ h, ¬ recLive c h
  ⟨wf.fix (C := fun _ ↦ Prop) f, fun t ↦
    iff_of_eq (wf.fix_eq (C := fun _ ↦ Prop) f t)⟩

/-- Equality of solutions only needs equality of the incoming cancellation
cones. A fork that leaves a cone alone cannot change the answers inside it. -/
theorem agreeOn {r s : Name → Name → Prop} (wf : WellFounded r)
    {a b : Name → Prop} (ha : Solves r a) (hb : Solves s b)
    (keep : Name → Prop) (closed : ∀ t, keep t → ∀ c, r c t → keep c)
    (same : ∀ t, keep t → ∀ c, r c t ↔ s c t) (t : Name) :
    keep t → (a t ↔ b t) :=
  wf.induction (C := fun x ↦ keep x → (a x ↔ b x)) t fun x ih hx ↦
    let mem := same x hx
    let step := fun c (h : r c x) ↦ not_congr (ih c h (closed x hx c h))
    (ha x).trans (Iff.trans
      ⟨fun f c k ↦ (step c ((mem c).mpr k)).mp (f c ((mem c).mpr k)),
       fun f c k ↦ (step c k).mpr (f c ((mem c).mp k))⟩ (hb x).symm)

theorem unique {r : Name → Name → Prop} (wf : WellFounded r)
    {a b : Name → Prop} (ha : Solves r a) (hb : Solves r b) (x : Name) :
    a x ↔ b x :=
  agreeOn wf ha hb (fun _ ↦ True) (fun _ _ _ _ ↦ trivial) (fun _ _ _ ↦ Iff.rfl) x trivial

/-- Looking back into a fixed history r from an extension s, no effective
new incoming edge reaches t. The formulation needs no decidable equality. -/
def Free (r s : Name → Name → Prop) (b : Name → Prop) (t : Name) : Prop :=
  ∀ c, s c t → b c → r c t

/-- On old cells the extension acts as a mask, even when the extension
has its own arbitrarily deep cancellation chains. -/
theorem residual {r s : Name → Name → Prop} {b : Name → Prop}
    (hb : Solves s b) (t : Name) (retain : ∀ c, r c t → s c t) :
    b t ↔ Free r s b t ∧ ∀ c, r c t → ¬ b c :=
  ⟨fun h ↦ ⟨fun c e on ↦ ((hb t).mp h c e on).elim,
      fun c k ↦ (hb t).mp h c (retain c k)⟩,
   fun h ↦ (hb t).mpr fun c e on ↦ h.2 c (h.1 c e on) on⟩

/-- Matching effective masks suffice for equality throughout the old
graph, including old controls. The two new suffixes need not be isomorphic. -/
theorem sameMask {r s u : Name → Name → Prop} (wf : WellFounded r)
    {a b : Name → Prop} (ha : Solves s a) (hb : Solves u b)
    (old : Name → Prop) (closed : ∀ x, old x → ∀ y, r y x → old y)
    (left : ∀ x, old x → ∀ y, r y x → s y x)
    (right : ∀ x, old x → ∀ y, r y x → u y x)
    (same : ∀ x, old x → (Free r s a x ↔ Free r u b x)) (x : Name) :
    old x → (a x ↔ b x) :=
  wf.induction (C := fun t ↦ old t → (a t ↔ b t)) x fun t ih ht ↦
    let step := fun c (k : r c t) ↦ not_congr (ih c k (closed t ht c k))
    (residual ha t (left t ht)).trans (Iff.trans
      (and_congr (same t ht)
        ⟨fun f c k ↦ (step c k).mp (f c k), fun f c k ↦ (step c k).mpr (f c k)⟩)
      (residual hb t (right t ht)).symm)

/-- A retraction followed by a matching live redo is transparent on
*all old cells*, even down chains of controls. It is enough that every new
edge into the old set has an inactive source. Old edges are preserved. -/
theorem neutral {r s : Name → Name → Prop} (wf : WellFounded r)
    {a b : Name → Prop} (ha : Solves r a) (hb : Solves s b)
    (old : Name → Prop) (closed : ∀ x, old x → ∀ y, r y x → old y)
    (retain : ∀ x, old x → ∀ y, r y x → s y x)
    (quiet : ∀ x, old x → ∀ y, s y x → b y → r y x) (x : Name) :
    old x → (a x ↔ b x) :=
  sameMask wf ha hb old closed (fun _ _ _ h ↦ h) retain
    (fun t ht ↦ ⟨fun _ ↦ quiet t ht, fun _ _ h _ ↦ h⟩) x

/-- A live redo suppresses its target even if another redo does the same. -/
theorem quietTarget {s : Name → Name → Prop} {b : Name → Prop} (hb : Solves s b)
    {u v : Name} (edge : s v u) (live : b v) : ¬ b u :=
  fun on ↦ (hb u).mp on v edge live

/-- A ticket associates a step with the undo group that took it back.
Closing a fresh ticket leaves all older tickets untouched. -/
theorem ticket (openBefore : Item → Name → Prop) (picked : Item → Prop) (id : Name)
    (fresh : ∀ x, ¬ openBefore x id) (x : Item) (k : Name) :
    ((openBefore x k ∨ (picked x ∧ k = id)) ∧ k ≠ id) ↔ openBefore x k :=
  ⟨fun e ↦ e.1.elim (fun h ↦ h) (fun p ↦ (e.2 p.2).elim),
    fun h ↦ ⟨Or.inl h, fun eq ↦ fresh x (eq ▸ h)⟩⟩

#print axioms residual
#print axioms sameMask
#print axioms neutral
#print axioms quietTarget
#print axioms ticket
#print axioms evaluation
#print axioms agreeOn
#print axioms unique
#print axioms slots
#print axioms exactMarks
#print axioms restore

end AtomicUndo
