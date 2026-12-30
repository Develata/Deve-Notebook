import Std

/-!
One event may touch several tracks. All slots of one event share an identity
at this level. The order follows ALL dependencies, including evidence edges.
Predicates describe the reference history, not extra fields available to a reader.
-/
namespace Projection

structure Graph (E D : Type) where
  lt : E → E → Prop
  wf : WellFounded lt
  irrefl : ∀ x, ¬lt x x
  trans : ∀ {x y z}, lt x y → lt y z → lt x z
  track : D → E → Prop
  belongs : ∀ x, ∃ d, track d x
  live : E → Prop
  split : ∀ x, live x ∨ ¬live x
  safe : ∀ {d x r}, track d x → ¬live x → track d r → live r → lt x r
  root : E → Prop
  edge : E → E → Prop
  earlier : ∀ {x y}, edge x y → lt x y
  path : ∀ {x y}, lt x y → ∃ z, edge z y ∧ (x = z ∨ lt x z)
  head : E → E → Prop

variable {E D : Type} (g : Graph E D)

def Below (x y : E) := x = y ∨ g.lt x y
def Past (x : E) := ∃ r, g.root r ∧ Below g x r

inductive Visit : E → Prop
  | start {r} : g.root r → Visit r
  | direct {y x} : Visit y → g.live y → g.edge x y → Visit x
  | across {y x} : Visit y → ¬g.live y → g.head x y → g.live x → Visit x

/-- Rows are required only where the walk stops at a deleted event. -/
structure Rows : Prop where
  inside : ∀ {y m}, Visit g y → ¬g.live y → g.head m y → g.lt m y
  cover : ∀ {y}, Visit g y → ¬g.live y → ∃ home, g.track home y ∧
    ∀ {d x}, d ≠ home → g.track d x → g.lt x y →
      ∃ m, g.track d m ∧ g.head m y ∧ Below g x m

theorem precedes {x y : E} (xy : g.lt x y) (h : Past g y) : Past g x :=
  let ⟨r, hr, yr⟩ := h
  ⟨r, hr, .inr (yr.elim (fun e ↦ e ▸ xy) (g.trans xy))⟩

variable (rows : Rows g)

include rows in
theorem sound {x : E} (h : Visit g x) : Past g x :=
  Visit.rec (motive := fun x _ ↦ Past g x)
    (fun root ↦ ⟨_, root, .inl rfl⟩)
    (fun _ _ e ih ↦ precedes g (g.earlier e) ih)
    (fun v gone a _ ih ↦ precedes g (rows.inside v gone a) ih) h

/-- Every ancestor lies at or before an actual stop, or was directly visited. -/
theorem stop {x : E} (h : Past g x) :
    Visit g x ∨ ∃ y, Visit g y ∧ ¬g.live y ∧ Below g x y :=
  let ⟨r, hr, xr⟩ := h
  g.wf.induction (C := fun z ↦ Visit g z → Below g x z →
      Visit g x ∨ ∃ y, Visit g y ∧ ¬g.live y ∧ Below g x y) r
    (fun y ih v xy ↦ (g.split y).elim
      (fun alive ↦ xy.elim (fun eq ↦ .inl (eq.symm ▸ v)) fun earlier ↦
        let ⟨z, e, xz⟩ := g.path earlier
        ih z (g.earlier e) (.direct v alive e) xz)
      (fun gone ↦ .inr ⟨y, v, gone, xy⟩)) (.start hr) xr

/-- An event on the same track as an earlier retained event is retained. -/
theorem above {x m : E} {d : D} (live : g.live x) (dx : g.track d x)
    (dm : g.track d m) (sub : Below g x m) : g.live m :=
  (g.split m).elim id fun gone ↦
    let mx := g.safe dm gone dx live
    (g.irrefl m (sub.elim (fun eq ↦ eq ▸ mx) (g.trans mx))).elim

include rows in
theorem complete {x : E} (live : g.live x) (h : Past g x) : Visit g x :=
  let ⟨r, hr, xr⟩ := h
  let ⟨d, dx⟩ := g.belongs x
  g.wf.induction (C := fun y ↦ Visit g y → Below g x y → Visit g x) r
    (fun y ih v xy ↦ xy.elim (fun eq ↦ eq.symm ▸ v) fun earlier ↦
      (g.split y).elim
        (fun hy ↦
          let ⟨z, e, xz⟩ := g.path earlier
          ih z (g.earlier e) (.direct v hy e) xz)
        (fun gone ↦
          let ⟨home, hy, cover⟩ := rows.cover v gone
          have diff : d ≠ home := fun eq ↦ gone (above g live dx (eq.symm ▸ hy) xy)
          let ⟨m, dm, link, xm⟩ := cover diff dx earlier
          let keep := above g live dx dm xm
          ih m (rows.inside v gone link) (.across v gone link keep) xm)) (.start hr) xr

#print axioms sound
#print axioms stop
#print axioms above
#print axioms complete

/-- Each deleted row stores the historical OR, not just its last window. -/
def Seen (w : E → Prop) (y : E) := ∃ e, Below g e y ∧ w e

include rows in
theorem windows (w : E → Prop) :
    (∃ x, Past g x ∧ w x) ↔ (∃ x, Visit g x ∧ g.live x ∧ w x) ∨
      ∃ y, Visit g y ∧ ¬g.live y ∧ Seen g w y :=
  ⟨fun ⟨x, hx, wx⟩ ↦ (stop g hx).elim
      (fun v ↦ (g.split x).elim (fun k ↦ .inl ⟨x, v, k, wx⟩)
        (fun n ↦ .inr ⟨x, v, n, x, .inl rfl, wx⟩))
      (fun ⟨y, v, n, xy⟩ ↦ .inr ⟨y, v, n, x, xy, wx⟩),
   fun cases ↦ cases.elim
      (fun ⟨x, v, _, wx⟩ ↦ ⟨x, sound g rows v, wx⟩)
      (fun ⟨_, v, _, x, xy, wx⟩ ↦
        let p := sound g rows v
        ⟨x, xy.elim (fun e ↦ e.symm ▸ p) (fun lt ↦ precedes g lt p), wx⟩)⟩

def Old (d : D) (x : E) := g.track d x ∧ ¬g.live x
def Top (d : D) (x : E) := Old g d x ∧ ∀ y, Old g d y → ¬g.lt x y
def Touch (d : D) := ∃ r, Visit g r ∧ g.live r ∧ g.track d r
def Named (x : E) := Visit g x ∨ ∃ y, Visit g y ∧ ¬g.live y ∧ g.head x y

include rows in
/-- Keep both visited events and all the IDs named in a visited boundary row.
Their restriction to a track covers every maximal ancestor on that track. -/
theorem relay {d : D} {x : E} (dx : g.track d x) (px : Past g x)
    (maximal : ∀ z, g.track d z → Past g z → ¬g.lt x z) : Named g x :=
  (stop g px).elim Or.inl fun ⟨y, v, n, xy⟩ ↦
    xy.elim (fun eq ↦ .inl (eq.symm ▸ v)) fun lt ↦
      let ⟨home, hy, cover⟩ := rows.cover v n
      let py := sound g rows v
      have diff : d ≠ home := fun eq ↦ maximal y (eq.symm ▸ hy) py lt
      let ⟨z, dz, link, xz⟩ := cover diff dx lt
      let pz := precedes g (rows.inside v n link) py
      xz.elim (fun eq ↦ .inr ⟨y, v, n, eq.symm ▸ link⟩)
        (fun before ↦ (maximal z dz pz before).elim)

include rows in
theorem namedPast {x : E} (h : Named g x) : Past g x :=
  h.elim (sound g rows)
    (fun ⟨_, v, n, a⟩ ↦ precedes g (rows.inside v n a) (sound g rows v))

#print axioms relay
#print axioms namedPast

include rows in
theorem hit {d : D} {x : E} (mx : Top g d x) (hx : Past g x) :
    Touch g d ∨ Named g x :=
  (stop g hx).elim (fun v ↦ .inr (.inl v)) fun ⟨y, v, n, xy⟩ ↦
    xy.elim (fun eq ↦ .inr (.inl (eq.symm ▸ v))) fun lt ↦
      let ⟨home, hy, cover⟩ := rows.cover v n
      have diff : d ≠ home := fun eq ↦ mx.2 y ⟨eq.symm ▸ hy, n⟩ lt
      let ⟨z, dz, link, xz⟩ := cover diff mx.1.1 lt
      (g.split z).elim (fun k ↦ .inl ⟨z, .across v n link k, k, dz⟩)
        (fun nz ↦ xz.elim (fun eq ↦ .inr (.inr ⟨y, v, n, eq.symm ▸ link⟩))
          (fun before ↦ (mx.2 z ⟨dz, nz⟩ before).elim))

#print axioms windows
#print axioms hit

include rows in
theorem member {d : D} {x : E} (mx : Top g d x) :
    Past g x ↔ Touch g d ∨ Named g x :=
  ⟨hit g rows mx, fun yes ↦ yes.elim
    (fun ⟨_, v, k, dr⟩ ↦ precedes g (g.safe mx.1.1 mx.1.2 dr k) (sound g rows v))
    (namedPast g rows)⟩

def TopsCover (d : D) := ∀ x, Old g d x → ∃ m, Top g d m ∧ Below g x m

include rows in
theorem coverage {d : D} (finite : TopsCover g d) [Decidable (Touch g d)] :
    (∀ x, Old g d x → Past g x) ↔ Touch g d ∨ (∀ m, Top g d m → Named g m) :=
  ⟨fun all ↦ if h : Touch g d then .inl h
     else .inr fun m hm ↦ (hit g rows hm (all m hm.1)).resolve_left h,
   fun yes x hx ↦
     let ⟨m, hm, xm⟩ := finite x hx
     let p := (member g rows hm).mpr (yes.imp_right fun all ↦ all m hm)
     xm.elim (fun eq ↦ eq.symm ▸ p) (fun lt ↦ precedes g lt p)⟩

/-- Without a promise of incomparability the whole-start questions for
subsets of the erased track distinguish every different set of maxima. -/
theorem oldRoots {d : D} (finite : TopsCover g d) (sub : ∀ r, g.root r → Old g d r) :
    (∀ x, Old g d x → Past g x) ↔ ∀ m, Top g d m → g.root m :=
  ⟨fun all m hm ↦
     let ⟨r, hr, mr⟩ := all m hm.1
     mr.elim (fun eq ↦ eq.symm ▸ hr) (fun lt ↦ (hm.2 r (sub r hr) lt).elim),
   fun all x hx ↦
     let ⟨m, hm, xm⟩ := finite x hx
     ⟨m, all m hm, xm⟩⟩

/-- On a covered parent past, the retained key table decides whether an
Undo would reach deleted primaries. No conclusion for a partial base. -/
theorem keyHit (old basis key : E → Prop) (covers : ∀ x, old x → basis x) :
    (∃ x, old x ∧ key x) ↔ ∃ x, basis x ∧ old x ∧ key x :=
  ⟨fun ⟨x, h, k⟩ ↦ ⟨x, covers x h, h, k⟩, fun ⟨x, _, h, k⟩ ↦ ⟨x, h, k⟩⟩

#print axioms member
#print axioms coverage
#print axioms oldRoots
#print axioms keyHit
end Projection
