import Std

/-!
Local history starts. In §1 edges point from older to newer text events.
In §2 an edge means logical implication, including between documents.
Nothing here assumes that a device may delete, or verifies wire evidence.
-/
namespace Start

variable {V : Type}

def Critical (lt : V → V → Prop) (old : V → Prop) :=
  ∀ x y, old x → ¬old y → lt x y

def Head (lt : V → V → Prop) (old : V → Prop) (h : V) :=
  old h ∧ ∀ z, lt h z → ¬old z

def Root (lt : V → V → Prop) (old : V → Prop) (r : V) :=
  ¬old r ∧ ∀ z, lt z r → old z

/-- A strict path is one edge or can be split at an interior vertex.
The two cofinality hypotheses are the uses of finiteness of the DAG. -/
theorem bridge (lt edge : V → V → Prop) (old : V → Prop)
    (trans : ∀ x y z, lt x y → lt y z → lt x z)
    (single : ∀ x y, edge x y → lt x y)
    (split : ∀ x y, lt x y → edge x y ∨ ∃ z, lt x z ∧ lt z y)
    (last : ∀ x, old x → ∃ h, Head lt old h ∧ (x = h ∨ lt x h))
    (first : ∀ y, ¬old y → ∃ r, Root lt old r ∧ (r = y ∨ lt r y)) :
    Critical lt old ↔ ∀ h r, Head lt old h → Root lt old r → edge h r :=
  ⟨fun c h r a b ↦
     match split h r (c h r a.1 b.1) with
     | .inl e => e
     | .inr ⟨z, hz, zr⟩ => (a.2 z hz (b.2 z zr)).elim,
   fun all x y a b ↦
     let ⟨h, h₀, xh⟩ := last x a
     let ⟨r, r₀, ry⟩ := first y b
     let hr := single h r (all h r h₀ r₀)
     let xr : lt x r := xh.elim (fun eq ↦ eq.symm ▸ hr) (fun p ↦ trans x h r p hr)
     ry.elim (fun eq ↦ eq ▸ xr) (fun p ↦ trans x r y xr p)⟩

/-- Comparable with every parent-closed pin, even an old branch on
which the last event in this document predates the current frontier. -/
theorem pin (lt : V → V → Prop) (old view : V → Prop)
    (c : Critical lt old) (down : ∀ x y, lt x y → view y → view x)
    [DecidablePred old] [Decidable (∃ y, view y ∧ ¬old y)] :
    (∀ x, old x → view x) ∨ (∀ x, view x → old x) :=
  if hy : ∃ y, view y ∧ ¬old y then
    let ⟨y, mem, new⟩ := hy
    .inl (fun x hx ↦ down x y (c x y hx new) mem)
  else
    .inr (fun x hx ↦ if ho : old x then ho else (hy ⟨x, hx, ho⟩).elim)

/-- Characterise the minimum information for *all* local cut probes.
Lengths need not fill the interval. A greatest allowed length under the
pin suffices, and a correct signature cannot identify two such answers. -/
def Answers (ok : Nat → Prop) (q k : Nat) := ok k ∧ k ≤ q

theorem probes (ok : Nat → Prop) (q r m n : Nat)
    (a : Answers ok q m) (b : Answers ok r n)
    (u : ∀ k, Answers ok q k → k ≤ m) (v : ∀ k, Answers ok r k → k ≤ n) :
    (∀ k, Answers ok q k ↔ Answers ok r k) ↔ m = n :=
  ⟨fun e ↦ Nat.le_antisymm (v m ((e m).mp a)) (u n ((e n).mpr b)),
   fun eq k ↦
     ⟨fun h ↦ ⟨h.1, Nat.le_trans (u k h) (eq.symm ▸ b.2)⟩,
      fun h ↦ ⟨h.1, Nat.le_trans (v k h) (eq ▸ a.2)⟩⟩⟩

#print axioms bridge
#print axioms pin
#print axioms probes

inductive Path (e : V → V → Prop) : V → V → Prop where
  | here (x : V) : Path e x x
  | step {x y z : V} : e x y → Path e y z → Path e x z

def Closed (e : V → V → Prop) (s : V → Prop) :=
  ∀ x y, s x → e x y → s y

def Good (e : V → V → Prop) (bad : V → Prop) (x : V) :=
  ∀ y, Path e x y → ¬bad y

def Feasible (e : V → V → Prop) (bad s : V → Prop) :=
  Closed e s ∧ ∀ y, s y → ¬bad y

theorem follow (e : V → V → Prop) (s : V → Prop) (cl : Closed e s)
    {x z : V} (p : Path e x z) (a : s x) : s z :=
  match p with
  | .here _ => a
  | .step f rest => follow e s cl rest (cl _ _ a f)

theorem greatest (e : V → V → Prop) (bad : V → Prop) :
    Feasible e bad (Good e bad) ∧
    ∀ s, Feasible e bad s → ∀ x, s x → Good e bad x :=
  ⟨⟨fun _ _ safe edge z p ↦ safe z (.step edge p),
    fun y safe ↦ safe y (.here y)⟩,
   fun s ok _ a y p ↦ ok.2 y (follow e s ok.1 p a)⟩

theorem floors (e : V → V → Prop) (bad required : V → Prop) :
    (∃ s, Feasible e bad s ∧ ∀ x, required x → s x) ↔
    (∀ x, required x → Good e bad x) :=
  ⟨fun ⟨s, ok, holds⟩ x a ↦ (greatest e bad).2 s ok x (holds x a),
   fun a ↦ ⟨Good e bad, (greatest e bad).1, a⟩⟩

#print axioms follow
#print axioms greatest
#print axioms floors

/- Now V ranges over controls only. Edge x y means Revert x names y.
Hit u means a direct Undo reaches an old primary. -/
def Touch (edge : V → V → Prop) (hit : V → Prop) (x : V) :=
  ∃ y, Path edge x y ∧ hit y

theorem outside (e : V → V → Prop) (old : V → Prop)
    (closed : ∀ x y, ¬old x → e x y → ¬old y) {x z : V}
    (p : Path e x z) (a : ¬old x) : ¬old z :=
  follow e (fun y ↦ ¬old y) closed p a

/-- No control in the suffix reaches the prefix iff both *local*
violations are absent. Each old control must reach an old primary. -/
theorem barriers (edge : V → V → Prop) (old hit : V → Prop)
    (nonempty : ∀ x, old x → Touch edge hit x) :
    (∀ x, ¬old x → ¬Touch edge hit x) ↔
    ((∀ x, ¬old x → ¬hit x) ∧ (∀ x y, ¬old x → edge x y → ¬old y)) :=
  ⟨fun ok ↦
     ⟨fun x a h ↦ ok x a ⟨x, .here x, h⟩,
      fun x y a f b ↦
        let ⟨z, p, h⟩ := nonempty y b
        ok x a ⟨z, .step f p, h⟩⟩,
   fun ⟨avoid, closed⟩ _ a ⟨z, p, h⟩ ↦ avoid z (outside edge old closed p a) h⟩

/- In a fixed decision's strict past, a boundary y summarises only
windows below y. The cover hypothesis must be checked for this query. -/
def Saw (past shows : V → Prop) := ∃ z, past z ∧ shows z

theorem windows (past live boundary shows : V → Prop) (below : V → V → Prop)
    (cover : ∀ z, past z ↔ live z ∨ ∃ y, boundary y ∧ below y z) :
    Saw past shows ↔ Saw live shows ∨ ∃ y, boundary y ∧ Saw (below y) shows :=
  ⟨fun ⟨z, p, s⟩ ↦
     match (cover z).mp p with
     | .inl a => .inl ⟨z, a, s⟩
     | .inr ⟨y, b, h⟩ => .inr ⟨y, b, z, h, s⟩,
   fun cases ↦
     match cases with
     | .inl ⟨z, a, s⟩ => ⟨z, (cover z).mpr (.inl a), s⟩
     | .inr ⟨y, b, z, h, s⟩ => ⟨z, (cover z).mpr (.inr ⟨y, b, h⟩), s⟩⟩

#print axioms outside
#print axioms barriers
#print axioms windows

/- Here the vertices are *exposed boundaries* only, with the order
inherited from all dependencies. It must be known to the decoder. -/
def First (lt : V → V → Prop) (seen : V → Prop) (x : V) :=
  seen x ∧ ∀ y, lt y x → ¬seen y

def Above (lt : V → V → Prop) (marks : V → Prop) (x : V) :=
  ∃ y, marks y ∧ (y = x ∨ lt y x)

theorem descend (lt : V → V → Prop) (seen : V → Prop)
    (trans : ∀ x y z, lt x y → lt y z → lt x z)
    [∀ x, Decidable (∃ y, lt y x ∧ seen y)] {x : V}
    (acc : Acc lt x) (sx : seen x) : Above lt (First lt seen) x :=
  match acc with
  | .intro x earlier =>
    if h : ∃ y, lt y x ∧ seen y then
      let ⟨y, yx, sy⟩ := h
      let ⟨z, f, zy⟩ := descend lt seen trans (earlier y yx) sy
      ⟨z, f, .inr (zy.elim (fun eq ↦ eq.symm ▸ yx) (fun e ↦ trans z y x e yx))⟩
    else
      ⟨x, ⟨sx, fun y yx sy ↦ h ⟨y, yx, sy⟩⟩, .inl rfl⟩

theorem compact (lt : V → V → Prop) (seen : V → Prop)
    (trans : ∀ x y z, lt x y → lt y z → lt x z)
    (wf : WellFounded lt) (up : ∀ x y, lt x y → seen x → seen y)
    [∀ x, Decidable (∃ y, lt y x ∧ seen y)] (x : V) :
    seen x ↔ Above lt (First lt seen) x :=
  ⟨descend lt seen trans (wf.apply x),
   fun ⟨y, f, yx⟩ ↦ yx.elim (fun eq ↦ eq ▸ f.1) (fun e ↦ up y x e f.1)⟩

/-- Any representation using positive boundary marks and the order
must keep all first marks. This says nothing about arbitrary codecs. -/
theorem essential (lt : V → V → Prop) (seen marks : V → Prop)
    (works : ∀ x, seen x ↔ Above lt marks x) (x : V) (f : First lt seen x) :
    marks x :=
  let ⟨y, m, yx⟩ := (works x).mp f.1
  yx.elim (fun eq ↦ eq ▸ m)
    (fun e ↦ (f.2 y e ((works y).mpr ⟨y, m, .inl rfl⟩)).elim)

#print axioms descend
#print axioms compact
#print axioms essential
end Start
