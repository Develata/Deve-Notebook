import Std

/-!
# Pruning a control graph for fixed observations

Edges point from a controller to its older targets. A witness for x → y is a route
from y to a requested output that never visits another target of x. The results
concern derived evaluation edges only. Identities and declared targets stay fixed.
-/

namespace ControlReduction

variable {V : Type}

/-- The guard applies to every vertex strictly after the start. -/
inductive Route (r : V → V → Prop) (guard : V → Prop) : V → V → Prop where
  | stop (t) : Route r guard t t
  | step {t z o} : r t z → guard z → Route r guard z o → Route r guard t o

/-- Keep exactly the edges with a witness for this observation. -/
def Keep (r : V → V → Prop) (out : V → Prop) (x y : V) : Prop :=
  r x y ∧ ∃ o, out o ∧ Route r (fun z ↦ ¬ r x z) y o

/-- The same set of enabled old items is used before and after pruning. -/
def Solves (r : V → V → Prop) (enabled live : V → Prop) : Prop :=
  ∀ t, live t ↔ enabled t ∧ ∀ x, r x t → ¬ live x

variable {r s : V → V → Prop} {out enabled a b : V → Prop} {t o : V}

/-- Any shortcut from a common live source to a route of disagreements
would have a last landing point. Its retained edge would kill both values. -/
theorem avoid (ha : Solves r enabled a) (hb : Solves s enabled b)
    (retain : ∀ x y, Keep r out x y → s x y)
    {x : V} (ax : a x) (bx : b x)
    (p : Route r (fun z ↦ ¬ (a z ↔ b z)) t o) :
    out o → ¬ (a t ↔ b t) → ¬ r x t ∧ Route r (fun z ↦ ¬ r x z) t o :=
  let last := fun (y z : V) (hz : out z) (d : ¬ (a y ↔ b y))
      (q : Route r (fun w ↦ ¬ r x w) y z) (e : r x y) ↦
    d ⟨fun hy ↦ ((ha y).mp hy |>.2 x e ax).elim,
       fun hy ↦ ((hb y).mp hy |>.2 x (retain x y ⟨e, z, hz, q⟩) bx).elim⟩
  Route.rec
    (motive := fun y z _ ↦ out z → ¬ (a y ↔ b y) →
      ¬ r x y ∧ Route r (fun w ↦ ¬ r x w) y z)
    (fun y hy d ↦ ⟨last y y hy d (.stop y), .stop y⟩)
    (fun {y _ z} e d _ ih hz diff ↦
      let tail := ih hz d
      let route := Route.step e tail.1 tail.2
      ⟨last y z hz diff route, route⟩) p

/-- No disagreement can propagate to an observed vertex. The induction walks
toward newer items, prepending one vertex when its value is needed. -/
theorem agreeAlong (wf : WellFounded r) (ha : Solves r enabled a)
    (hb : Solves s enabled b) (sub : ∀ x y, s x y → r x y)
    (retain : ∀ x y, Keep r out x y → s x y) (ho : out o) (start : V) :
    Route r (fun z ↦ ¬ (a z ↔ b z)) start o → (a start ↔ b start) :=
  wf.induction (C := fun y ↦ Route r (fun z ↦ ¬ (a z ↔ b z)) y o → (a y ↔ b y))
    start fun y ih p ↦ Classical.byContradiction fun d ↦
      let same := fun x (e : r x y) ↦ ih x e (.step e d p)
      d ⟨fun ay ↦
          let h := (ha y).mp ay
          (hb y).mpr ⟨h.1, fun x ex bx ↦
            let e := sub x y ex
            h.2 x e ((same x e).mpr bx)⟩,
         fun byLive ↦
          (ha y).mpr ⟨((hb y).mp byLive).1, fun x e ax ↦
            (avoid ha hb retain ax ((same x e).mp ax) p ho d).1 e⟩⟩

/-- Simultaneous pruning works for every external mask. The omitted edges can
be any subset of the unwitnessed edges. -/
theorem preserve (wf : WellFounded r) (ha : Solves r enabled a)
    (hb : Solves s enabled b) (sub : ∀ x y, s x y → r x y)
    (retain : ∀ x y, Keep r out x y → s x y) (ho : out o) : a o ↔ b o :=
  agreeAlong wf ha hb sub retain ho o (.stop o)

theorem reduced (wf : WellFounded r) (ha : Solves r enabled a)
    (hb : Solves (Keep r out) enabled b) (ho : out o) : a o ↔ b o :=
  preserve wf ha hb (fun _ _ h ↦ h.1) (fun _ _ h ↦ h) ho

/-- Transfer a witnessed path while preserving membership in a component. -/
theorem transfer {part good other : V → Prop}
    (edge : ∀ u v, part u → r u v → part v ∧ s u v)
    (guard : ∀ v, good v → other v) (p : Route r good t o) :
    part t → part o ∧ Route s other t o :=
  Route.rec (motive := fun y z _ ↦ part y → part z ∧ Route s other y z)
    (fun y hy ↦ ⟨hy, .stop y⟩)
    (fun {y w _} e d _ ih hy ↦
      let next := edge y w hy e
      let rest := ih next.1
      ⟨rest.1, .step next.2 (guard w d) rest.2⟩) p

/-- The targets of an included source are complete and unchanged. -/
def Closed (r : V → V → Prop) (part : V → Prop) : Prop :=
  ∀ x y, part x → r x y → part y

def slice (r : V → V → Prop) (part : V → Prop) (x y : V) : Prop :=
  part x ∧ r x y

/-- Observing the same names wherever present commutes with taking a closed version. -/
theorem restrict {part : V → Prop} (closed : Closed r part) (out : V → Prop) (x y : V) :
    Keep (slice r part) (fun z ↦ part z ∧ out z) x y ↔ part x ∧ Keep r out x y :=
  ⟨fun h ↦
    let hx := h.1.1
    ⟨hx, h.1.2, h.2.elim fun z hz ↦
      ⟨z, hz.1.2, (transfer (s := r) (part := part)
        (fun u v hu e ↦ ⟨closed u v hu e.2, e.2⟩)
        (fun _ no e ↦ no ⟨hx, e⟩) hz.2 (closed x y hx h.1.2)).2⟩⟩,
   fun h ↦
    ⟨⟨h.1, h.2.1⟩, h.2.2.elim fun z hz ↦
      let step := fun u v (hu : part u) (e : r u v) ↦
        And.intro (closed u v hu e) (show slice r part u v from ⟨hu, e⟩)
      let q := transfer step (other := fun w ↦ ¬ slice r part x w)
        (fun _ no e ↦ no e.2) hz.2 (closed x y h.1 h.2.1)
      ⟨z, ⟨q.1, hz.1⟩, q.2⟩⟩⟩

/-- Arbitrarily many closed versions may overlap. The union need only cover
the active graph, represented here by the whole vertex type. -/
theorem merge {I : Type} (part : I → V → Prop) (closed : ∀ i, Closed r (part i))
    (cover : ∀ x, ∃ i, part i x) (out : V → Prop) (x y : V) :
    Keep r out x y ↔ ∃ i, Keep (slice r (part i)) (fun z ↦ part i z ∧ out z) x y :=
  ⟨fun k ↦ (cover x).elim fun i hx ↦ ⟨i, (restrict (closed i) out x y).mpr ⟨hx, k⟩⟩,
   fun h ↦ h.elim fun i k ↦ ((restrict (closed i) out x y).mp k).2⟩

#print axioms avoid
#print axioms agreeAlong
#print axioms preserve
#print axioms reduced
#print axioms transfer
#print axioms restrict
#print axioms merge

/-- A source known to be inactive may lose all outgoing edges during this evaluation. -/
theorem silence (ha : Solves r enabled a) {part : V → Prop}
    (quiet : ∀ x, a x → part x) : Solves (slice r part) enabled a :=
  fun y ↦ (ha y).trans (and_congr Iff.rfl
    ⟨fun block x e ↦ block x e.2,
     fun block x e on ↦ block x ⟨quiet x on, e⟩ on⟩)

/-- Include a character precisely when the insertion acts and no deletion acts. -/
def Visible (live : V → Prop) (i : V) (deletes : V → Prop) : Prop :=
  live i ∧ ∀ y, deletes y → ¬ live y

/-- Once the insertion acts, its controllers are silent in both graphs.
It suffices to preserve deletion observations in the remaining graph. -/
theorem character (wf : WellFounded r) (ha : Solves r enabled a)
    (hb : Solves s enabled b) (sub : ∀ x y, s x y → r x y)
    (i : V) (deletes : V → Prop)
    (ins : ∀ x y, Keep r (fun z ↦ z = i) x y → s x y)
    (del : ∀ x y, Keep (slice r (fun z ↦ ¬ r z i)) deletes x y → s x y) :
    Visible a i deletes ↔ Visible b i deletes :=
  let direct := fun x (e : r x i) ↦ ins x i ⟨e, i, rfl, .stop i⟩
  let same := preserve wf ha hb sub ins rfl
  let part := fun z ↦ ¬ r z i
  let cut : WellFounded (slice r part) := Subrelation.wf (fun e ↦ e.2) wf
  let agree := fun (ai : a i) (bi : b i) (y : V) (dy : deletes y) ↦
    let aa := silence ha (part := part) (fun z az e ↦ (ha i).mp ai |>.2 z e az)
    let bb := silence hb (part := part) (fun z bz e ↦ (hb i).mp bi |>.2 z (direct z e) bz)
    preserve cut aa bb (fun x t e ↦ ⟨e.1, sub x t e.2⟩)
      (fun x t k ↦ ⟨k.1.1, del x t k⟩) dy
  ⟨fun h ↦ ⟨same.mp h.1, fun y d byLive ↦
     h.2 y d ((agree h.1 (same.mp h.1) y d).mpr byLive)⟩,
   fun h ↦ ⟨same.mpr h.1, fun y d ay ↦
     h.2 y d ((agree (same.mpr h.1) h.1 y d).mp ay)⟩⟩

#print axioms silence
#print axioms character

/-- A local name still reaches a requested output after external suppression. -/
def Cone (r : V → V → Prop) (out allowed : V → Prop) (x : V) : Prop :=
  allowed x ∧ ∃ z, out z ∧ Route r allowed x z

theorem upstream {allowed : V → Prop} {x : V} (xt : r x t)
    (ok : allowed x) (ct : Cone r out allowed t) : Cone r out allowed x :=
  ⟨ok, ct.2.elim fun z hz ↦ ⟨z, hz.1, .step xt ct.1 hz.2⟩⟩

/-- Replace the entire external input by its surviving cone. Extra local
suppressions are arbitrary but fixed to the same test on both sides. -/
theorem project (wf : WellFounded r) {allowed mask : V → Prop}
    (ha : Solves r (fun x ↦ allowed x ∧ mask x) a)
    (hb : Solves r (fun x ↦ Cone r out allowed x ∧ mask x) b) (ho : out o) :
    a o ↔ b o :=
  let step := fun (t : V) (ih : ∀ x, r x t → Cone r out allowed x → (a x ↔ b x))
      (ct : Cone r out allowed t) ↦
    Iff.intro
      (fun atLive : a t ↦
        let h := (ha t).mp atLive
        (hb t).mpr ⟨⟨ct, h.1.2⟩, fun x e bx ↦
          h.2 x e ((ih x e ((hb x).mp bx).1.1).mpr bx)⟩)
      (fun bt : b t ↦
        let h := (hb t).mp bt
        (ha t).mpr ⟨⟨ct.1, h.1.2⟩, fun x e ax ↦
          h.2 x e ((ih x e (upstream e ((ha x).mp ax).1.1 ct)).mp ax)⟩)
  let same := wf.induction (C := fun x ↦ Cone r out allowed x → (a x ↔ b x)) o step
  ⟨fun ao ↦ (same ⟨((ha o).mp ao).1.1, o, ho, .stop o⟩).mp ao,
   fun bo ↦ (same ((hb o).mp bo).1.1).mpr bo⟩

#print axioms upstream
#print axioms project

/-- Restrict all non-initial vertices of a route to their own surviving suffixes. -/
theorem suffixes {s₁ s₂ : V → Prop} (ho : out o)
    (p : Route r (fun x ↦ s₁ x ∧ s₂ x) t o) :
    Route r s₁ t o ∧ Route r (fun x ↦ Cone r out s₁ x ∧ s₂ x) t o :=
  Route.rec
    (motive := fun y z _ ↦ out z →
      Route r s₁ y z ∧ Route r (fun x ↦ Cone r out s₁ x ∧ s₂ x) y z)
    (fun y _ ↦ ⟨.stop y, .stop y⟩)
    (fun {_ _ z} e h _ ih hz ↦
      let tail := ih hz
      ⟨.step e h.1 tail.1, .step e ⟨⟨h.1, z, hz, tail.1⟩, h.2⟩ tail.2⟩)
    p ho

/-- The previous cone is sufficient when the new input only removes names. -/
theorem shrink (r : V → V → Prop) (out s₁ s₂ : V → Prop) (t : V) :
    Cone r out (fun x ↦ Cone r out s₁ x ∧ s₂ x) t ↔
      Cone r out (fun x ↦ s₁ x ∧ s₂ x) t :=
  ⟨fun h ↦ ⟨⟨h.1.1.1, h.1.2⟩, h.2.elim fun z hz ↦
    let p := transfer (part := fun _ ↦ True) (s := r) (other := fun x ↦ s₁ x ∧ s₂ x)
      (fun _ _ _ e ↦ ⟨trivial, e⟩) (fun _ ok ↦ ⟨ok.1.1, ok.2⟩) hz.2 trivial
    ⟨z, hz.1, p.2⟩⟩,
   fun h ↦ h.2.elim fun z hz ↦
    let p := suffixes hz.1 hz.2
    ⟨⟨⟨h.1.1, z, hz.1, p.1⟩, h.1.2⟩, z, hz.1, p.2⟩⟩

#print axioms suffixes
#print axioms shrink

theorem subset {small large : V → Prop} (inc : ∀ x, small x → large x)
    (h : Cone r out small t) : Cone r out large t :=
  ⟨inc t h.1, h.2.elim fun z hz ↦
    ⟨z, hz.1, (transfer (part := fun _ ↦ True) (s := r)
      (fun _ _ _ e ↦ ⟨trivial, e⟩) inc hz.2 trivial).2⟩⟩

/-- A path to an output witnesses membership in the cone along its whole length. -/
theorem again {ok : V → Prop} (h : Cone r out ok t) :
    Cone r out (Cone r out ok) t :=
  h.2.elim fun z hz ↦
    let p := Route.rec (r := r) (guard := ok)
      (motive := fun y w _ ↦ out w → Route r (Cone r out ok) y w)
      (fun y _ ↦ .stop y)
      (fun {_ _ w} e u tail ih hw ↦ .step e ⟨u, w, hw, tail⟩ (ih hw))
      hz.2 hz.1
    ⟨h, z, hz.1, p⟩

/-- Compute a simultaneous restriction from the separately projected inputs. -/
theorem intersection {I : Type} (part : I → V → Prop) (x : V) :
    Cone r out (fun v ↦ ∀ i, Cone r out (part i) v) x ↔
      Cone r out (fun v ↦ ∀ i, part i v) x :=
  ⟨fun h ↦ subset (fun _ p i ↦ (p i).1) h,
   fun h ↦ subset (fun _ p i ↦ subset (fun _ q ↦ q i) p) (again h)⟩

/-- One name can block multiple local vertices. Different names may overlap. -/
def allowed {B : Type} (base : V → Prop) (block : B → V → Prop) (names : B → Prop)
    (x : V) : Prop :=
  base x ∧ ∀ b, names b → ¬ block b x

/-- A nonempty union of survivor sets is computed by intersecting their cones
and projecting once more. No intermediate survivor set has to be published. -/
theorem combined {B I : Type} (first : I) (base : V → Prop) (block : B → V → Prop)
    (parts : I → B → Prop) (x : V) :
    Cone r out (fun v ↦ ∀ i, Cone r out (allowed base block (parts i)) v) x ↔
      Cone r out (allowed base block (fun b ↦ ∃ i, parts i b)) x :=
  (intersection (fun i ↦ allowed base block (parts i)) x).trans
    ⟨fun h ↦ subset (fun _ q ↦
      ⟨(q first).1, fun b hb ↦ hb.elim fun i hi ↦ (q i).2 b hi⟩) h,
     fun h ↦ subset (fun _ q i ↦ ⟨q.1, fun b hb ↦ q.2 b ⟨i, hb⟩⟩) h⟩

#print axioms subset
#print axioms again
#print axioms intersection
#print axioms combined

/-!
# Whole-button cancellation

A scope lists the buttons that remove one name. An input is the set of
buttons still unpressed. The empty scope accounts for permanent restrictions.
-/

variable {J B : Type}

def within (small large : J → Prop) : Prop := ∀ j, small j → large j

def row (r : V → V → Prop) (out base : V → Prop) (block : B → V → Prop)
    (scope : B → J → Prop) (unpressed : J → Prop) : V → Prop :=
  Cone r out (allowed base block (fun b ↦ within (scope b) unpressed))

/-- A set of unpressed buttons is read from the rows of the remaining names.
The permanent name guarantees that the family is nonempty. -/
theorem readRows (base : V → Prop) (block : B → V → Prop) (scope : B → J → Prop)
    (permanent : B) (empty : ∀ j, ¬ scope permanent j) (test : J → Prop) (x : V) :
    Cone r out (fun v ↦ ∀ i : {b // within (scope b) test},
        row r out base block scope (scope i.val) v) x ↔
      row r out base block scope test x :=
  let first : {b // within (scope b) test} := ⟨permanent, fun j h ↦ (empty j h).elim⟩
  let parts := fun (i : {b // within (scope b) test}) b ↦ within (scope b) (scope i.val)
  (combined (r := r) (out := out) first base block parts x).trans
    ⟨fun h ↦ subset (fun _ q ↦
      ⟨q.1, fun b hb ↦ q.2 b ⟨⟨b, hb⟩, fun _ e ↦ e⟩⟩) h,
     fun h ↦ subset (fun _ q ↦
       ⟨q.1, fun b hb ↦ hb.elim fun i hi ↦ q.2 b (fun j e ↦ i.property j (hi j e))⟩) h⟩

theorem antitone (base : V → Prop) (block : B → V → Prop) (scope : B → J → Prop)
    {p q : J → Prop} (pq : within p q) {x : V} (h : row r out base block scope q x) :
    row r out base block scope p x :=
  subset (fun _ z ↦ ⟨z.1, fun b u ↦ z.2 b (fun j e ↦ pq j (u j e))⟩) h

/-- Any antitone assignment of fixed cones to the named scopes is realizable
when each group's local targets may be arbitrary. Equal scopes agree. -/
theorem realize (scope : B → J → Prop) (rows : B → V → Prop)
    (desc : ∀ i j, within (scope i) (scope j) → ∀ v, rows j v → rows i v)
    (fixed : ∀ i v, Cone r out (rows i) v ↔ rows i v) (b : B) (x : V) :
    row r out (fun _ ↦ True) (fun i v ↦ ¬ rows i v) scope (scope b) x ↔ rows b x :=
  ⟨fun h ↦ (fixed b x).mp
      (subset (fun _ p ↦ Classical.byContradiction (p.2 b (fun _ e ↦ e))) h),
   fun h ↦ subset (fun v p ↦
     ⟨trivial, fun i le no ↦ no (desc i b le v p)⟩) ((fixed b x).mpr h)⟩

#print axioms readRows
#print axioms antitone
#print axioms realize

end ControlReduction
