import Nested

/-!
Finite paths point to the past. The first part factors the full scope through
original MAIN cuts. The second part concerns only new control obligations.
-/
namespace Relay

open Nested

variable {E L : Type} {d : E → E → Prop} {main : E → Prop} {line : E → L}
variable {s t x y : E}

def Off (d : E → E → Prop) (m : E → Prop) (x y : E) :=
  d x y ∧ ¬m x ∧ ¬m y

def Via (d : E → E → Prop) (m : E → Prop) (x y : E) :=
  ∃ z, Path d x z ∧ m z ∧ Path d z y

def Q (d : E → E → Prop) (m : E → Prop) (l : E → L) (x y : E) :=
  Off d m x y ∨ (¬m x ∧ ¬m y ∧ l x = l y ∧ x ≠ y ∧ Path d x y)

theorem concat {p : E → E → Prop} (a : Path p s x) (b : Path p x t) : Path p s t := by
  induction a with
  | here => exact b
  | step e _ ih => exact .step e (ih b)

#print axioms concat

theorem expanded (p : Path (Q d main line) s t) : Path d s t := by
  induction p with
  | here => exact .here _
  | step e _ ih =>
    exact e.elim (fun a ↦ .step a.1 ih) (fun a ↦ concat a.2.2.2.2 ih)

#print axioms expanded

theorem inside (p : Path (Off d main) x t) : Path (Q d main line) x t := by
  induction p with
  | here => exact .here _
  | step e _ ih => exact .step (.inl e) ih

#print axioms inside

theorem splitPath (p : Path d x y) (h : ¬main x) :
    Path (Off d main) x y ∨ Via d main x y := by
  induction p with
  | here i => exact .inl (.here i)
  | @step i j k e rest ih =>
    by_cases hj : main j
    · exact .inr ⟨j, .step e (.here j), hj, rest⟩
    rcases ih hj with q | ⟨z, a, b, c⟩
    · exact .inl (.step ⟨e, h, hj⟩ q)
    · exact .inr ⟨z, .step e a, b, c⟩

#print axioms splitPath

def Index (d : E → E → Prop) (m : E → Prop) (l : E → L)
    (known : E → Prop) (i : L) (t : E) :=
  ∃ z, known z ∧ ¬m z ∧ l z = i ∧ Path (Q d m l) z t

theorem fromIndex (h : ¬main x) (hit : Index d main line (Via d main x) (line x) t) :
    Path (Q d main line) x t := by
  obtain ⟨z, ⟨m, a, _, b⟩, off, eq, tail⟩ := hit
  by_cases same : x = z
  · exact same.symm ▸ tail
  exact .step (.inr ⟨h, off, eq.symm, same, concat a b⟩) tail

#print axioms fromIndex

/-- An off-line step needs only direct carries and its own line at its own MAIN cut. -/
theorem recurrence (h : ¬main x) :
    Path (Q d main line) x t ↔
    x = t ∨ (∃ y, Off d main x y ∧ Path (Q d main line) y t) ∨
      Index d main line (Via d main x) (line x) t := by
  constructor
  · intro p
    cases p with
    | here => exact .inl rfl
    | @step i j k e rest =>
      right
      rcases e with a | ⟨_, hj, eq, ne, path⟩
      · exact .inl ⟨j, a, rest⟩
      rcases splitPath path h with p | hit
      · cases p with
        | here => exact (ne rfl).elim
        | step edge tail => exact .inl ⟨_, edge, concat (inside tail) rest⟩
      · exact .inr ⟨j, hit, hj, eq.symm, rest⟩
  · rintro (rfl | ⟨j, e, rest⟩ | hit)
    · exact .here _
    · exact .step (.inl e) rest
    · exact fromIndex h hit

#print axioms recurrence

theorem indexDelta (b v : E → Prop) (i : L) (sub : ∀ z, b z → v z) :
    Index d main line v i t ↔ Index d main line b i t ∨
      Index d main line (fun z ↦ v z ∧ ¬b z) i t := by
  constructor
  · rintro ⟨z, vz, hz, e, p⟩
    by_cases bz : b z
    · exact .inl ⟨z, bz, hz, e, p⟩
    · exact .inr ⟨z, ⟨vz, bz⟩, hz, e, p⟩
  · rintro (⟨z, bz, hz, e, p⟩ | ⟨z, vz, hz, e, p⟩)
    · exact ⟨z, sub z bz, hz, e, p⟩
    · exact ⟨z, vz.1, hz, e, p⟩

#print axioms indexDelta

theorem fresh (b : E → Prop) (closed : ∀ i j, b i → d i j → b j)
    (base : ∀ m, Path d x m → main m → b m) :
    (Path (Q d main line) x t ∧ ¬b t) ↔ (Path d x t ∧ ¬b t) := by
  refine ⟨fun hp ↦ ⟨expanded hp.1, hp.2⟩, ?_⟩
  intro hp
  have full := retained d (Q d main line) main b closed
    (fun _ _ hi hj edge ↦ .inl ⟨edge, hi, hj⟩) hp.1 hp.2 base
  exact ⟨full.2.2, hp.2⟩

#print axioms fresh

/- r y x means y is strictly newer than x. Tests evaluate one possible grant. -/
variable {G : Type} {r : E → E → Prop} {allow : G → E → Prop}
variable {u v w : E → Prop}

def Cut (r : E → E → Prop) (v : E → Prop) :=
  ∀ {i j}, r i j → v i → v j

def Test (a : G → E → Prop) (u v : E → Prop) (g : G) :=
  ∀ i, u i → ¬v i → a g i

def Core (r : E → E → Prop) (a : G → E → Prop) (u : E → Prop) (x : E) :=
  u x ∧ ∃ g, ¬a g x ∧ ∀ y, r y x → u y → a g y

theorem exactTest (wf : WellFounded r) (closed : Cut r v) (g : G) :
    Test allow (Core r allow u) v g ↔ Test allow u v g := by
  refine ⟨fun ok x ↦ ?_, fun ok i h ↦ ok i h.1⟩
  induction x using wf.induction with
  | h x ih =>
    intro ux nx
    refine Classical.byContradiction fun bad ↦ ?_
    exact bad (ok x ⟨ux, g, bad, fun y lt uy ↦
      ih y lt uy (fun vy ↦ nx (closed lt vy))⟩ nx)

#print axioms exactTest

def Chain (r : E → E → Prop) := ∀ {i j k}, r i j → r j k → r i k

/-- Necessity among subsets of original checks, with all closed targets available. -/
theorem minimal (tr : Chain r) (sub : ∀ i, w i → u i)
    (sound : ∀ v, Cut r v → ∀ g, Test allow w v g → Test allow u v g)
    (hit : Core r allow u x) : w x := by
  obtain ⟨ux, g, bad, above⟩ := hit
  let dest := fun y ↦ y ≠ x ∧ ¬r y x
  have cut : Cut r dest := by
    intro i j e hi
    exact ⟨fun eq ↦ hi.2 (eq ▸ e), fun h ↦ hi.2 (tr e h)⟩
  refine Classical.byContradiction fun missing ↦ ?_
  have ok : Test allow w dest g := by
    intro i wi outside
    have ne : i ≠ x := fun eq ↦ missing (eq ▸ wi)
    exact above i (Classical.byContradiction fun no ↦ outside ⟨ne, no⟩) (sub i wi)
  exact bad (sound dest cut g ok x ux (fun hx ↦ hx.1 rfl))

#print axioms minimal

theorem trim (closed : Cut r v) :
    Core r allow (fun i ↦ u i ∧ ¬v i) x ↔ Core r allow u x ∧ ¬v x := by
  constructor
  · rintro ⟨⟨ux, nx⟩, g, bad, above⟩
    exact ⟨⟨ux, g, bad, fun y e h ↦ above y e ⟨h, fun vy ↦ nx (closed e vy)⟩⟩, nx⟩
  · rintro ⟨⟨ux, g, bad, above⟩, nx⟩
    exact ⟨⟨ux, nx⟩, g, bad, fun y e h ↦ above y e h.1⟩

#print axioms trim

def both (u v : E → Prop) (i : E) := u i ∨ v i

theorem compose (wf : WellFounded r) (tr : Chain r) :
    Core r allow (both u v) x ↔ Core r allow (both (Core r allow u) (Core r allow v)) x := by
  have sub : ∀ j, both (Core r allow u) (Core r allow v) j → both u v j :=
    fun _ h ↦ h.imp And.left And.left
  constructor
  · rintro ⟨h, g, bad, above⟩
    refine ⟨?_, g, bad, fun y e ok ↦ above y e (sub y ok)⟩
    exact h.imp (fun a ↦ ⟨a, g, bad, fun y e w ↦ above y e (.inl w)⟩)
      (fun a ↦ ⟨a, g, bad, fun y e w ↦ above y e (.inr w)⟩)
  · rintro ⟨h, g, bad, above⟩
    let cut := fun j ↦ ¬r j x
    have closed : Cut r cut := fun e b lt ↦ b (tr e lt)
    have ok : Test allow (both (Core r allow u) (Core r allow v)) cut g :=
      fun y a b ↦ above y (Classical.byContradiction b) a
    have left : Test allow u cut g :=
      (exactTest wf closed g).mp (fun j a ↦ ok j (.inl a))
    have right : Test allow v cut g :=
      (exactTest wf closed g).mp (fun j a ↦ ok j (.inr a))
    exact ⟨sub x h, g, bad, fun j e a ↦ a.elim
      (fun b ↦ left j b (fun no ↦ no e)) (fun b ↦ right j b (fun no ↦ no e))⟩

#print axioms compose

variable {A : Type} {price : E → Need A} {z : E}

-- Actor, at least OWN, ANY. All three capability levels are available for queries.
abbrev Review (A : Type) := A × Prop × Prop

def accepts (price : E → Need A) (g : Review A) (i : E) :=
  Pass g.1 g.2.1 g.2.2 (price i)

theorem noHigh {g : Review A} (bad : ¬accepts price g x) : ¬g.2.2 := by
  intro hi
  apply bad
  unfold accepts
  cases price x with
  | free => trivial
  | own => exact Or.inr hi
  | any => exact hi

#print axioms noHigh

theorem forcedOwn {g : Review A} (hit : Core r (accepts price) u y)
    (low : ¬g.2.2) (ok : accepts price g y) : price y = .own g.1 := by
  obtain ⟨_, h, bad, _⟩ := hit
  unfold accepts at ok bad
  cases e : price y with
  | free => rw [e] at bad; exact (bad trivial).elim
  | own a =>
    rw [e] at ok
    exact congrArg Need.own ((Or.resolve_right ok low).1.symm)
  | any => rw [e] at ok; exact (low ok).elim

#print axioms forcedOwn

/-- No chain of three retained controls, independently of the number of actors. -/
theorem heightTwo (tr : Chain r) (xy : r y x) (yz : r z y)
    (hx : Core r (accepts price) u x) (hy : Core r (accepts price) u y)
    (hz : Core r (accepts price) u z) : False := by
  obtain ⟨_, g, bad, above⟩ := hx
  have eq : price y = price z :=
    (forcedOwn hy (noHigh bad) (above y xy hy.1)).trans
      (forcedOwn hz (noHigh bad) (above z (tr yz xy) hz.1)).symm
  obtain ⟨_, j, no, passes⟩ := hy
  apply no
  unfold accepts
  rw [eq]
  exact passes z yz hz.1

#print axioms heightTwo
-- For any grant, the question at a principal upset determines the full query.
def Above (r : E → E → Prop) (i : E) := fun j ↦ j = i ∨ r j i

def profile (r : E → E → Prop) (a : G → E → Prop) (i : E) (g : G) :=
  ∀ j, Above r i j → a g j

theorem classify (tr : Chain r) (a b : G → E → Prop) :
    (∀ v, Cut r v → ∀ g, Test a (fun _ ↦ True) v g ↔ Test b (fun _ ↦ True) v g) ↔
    (∀ i g, profile r a i g ↔ profile r b i g) := by
  have key (a : G → E → Prop) (i : E) (g : G) :
      Test a (fun _ ↦ True) (fun j ↦ ¬Above r i j) g ↔ profile r a i g :=
    ⟨fun t j hj ↦ t j trivial (fun f ↦ f hj),
     fun p j _ neg ↦ p j (Classical.byContradiction neg)⟩
  constructor
  · intro h i g
    have closed : Cut r (fun j ↦ ¬Above r i j) := by
      intro x y e no hy
      exact no (.inr (hy.elim (fun eq ↦ eq ▸ e) (tr e)))
    exact (key a i g).symm.trans ((h _ closed g).trans (key b i g))
  · intro h dest closed g
    have recover (a : G → E → Prop) :
        Test a (fun _ ↦ True) dest g ↔ ∀ i, ¬dest i → profile r a i g := by
      constructor
      · intro t i out j le
        exact t j trivial (fun dj ↦ out (le.elim (fun eq ↦ eq ▸ dj) (fun e ↦ closed e dj)))
      · exact fun p i _ out ↦ p i out i (.inl rfl)
    rw [recover, recover]
    exact ⟨fun ha i out ↦ (h i g).mp (ha i out), fun hb i out ↦ (h i g).mpr (hb i out)⟩

#print axioms classify

-- For a fixed grant, two pure imports can be priced against one fixed base.
theorem sequential (a : G → E → Prop) (g : G) :
    (Test a u w g ∧ Test a v (both w u) g) ↔ Test a (both u v) w g := by
  constructor
  · rintro ⟨f, h⟩ i (ui | vi) out
    · exact f i ui out
    · by_cases ui : u i
      · exact f i ui out
      · exact h i vi (fun k ↦ k.elim out ui)
  · exact fun f ↦ ⟨fun i ui ↦ f i (.inl ui),
      fun i vi out ↦ f i (.inr vi) (fun wi ↦ out (.inl wi))⟩

#print axioms sequential

theorem eachHead (a : G → E → Prop) (g : G) :
    (Test a w u g ∧ Test a w v g) ↔ Test a w (fun i ↦ u i ∧ v i) g := by
  constructor
  · rintro ⟨f, h⟩ i wi out
    by_cases ui : u i
    · exact h i wi (fun vi ↦ out ⟨ui, vi⟩)
    exact f i wi ui
  · exact fun f ↦ ⟨fun i wi out ↦ f i wi (fun h ↦ out h.1),
      fun i wi out ↦ f i wi (fun h ↦ out h.2)⟩

#print axioms eachHead

/-- Each local history either starts with c, contains a local decision for c,
or obtained c on the first import on some destination path. -/
theorem origin (wf : WellFounded d) (has : E → Prop) (start : Prop)
    (writes checked : E → Prop)
    (step : ∀ i, has i → start ∨ writes i ∨ checked i ∨ ∃ j, d j i ∧ has j)
    (present : has x) :
    start ∨ ∃ j, Path (fun i k ↦ d k i) x j ∧ (writes j ∨ checked j) := by
  induction x using wf.induction with
  | h x ih =>
    rcases step x present with pin | act | paid | ⟨j, e, old⟩
    · exact .inl pin
    · exact .inr ⟨x, .here _, .inl act⟩
    · exact .inr ⟨x, .here _, .inr paid⟩
    rcases ih j e old with pin | ⟨k, p, w⟩
    · exact .inl pin
    exact .inr ⟨k, .step e p, w⟩

#print axioms origin

/-- Control incidence only. Live is evaluated with immutable original edges.
No assumption on the final order of visible characters is used here. -/
def Solves (edge : E → E → Prop) (version live : E → Prop) :=
  ∀ i, version i → (live i ↔ ∀ j, edge j i → version j → ¬live j)

theorem stable {old new allowed : E → Prop}
    (wf : WellFounded r) (sub : ∀ i, u i → v i)
    (a : Solves r u old) (b : Solves r v new)
    (extra : ∀ i j, r j i → v j → ¬u j → allowed j)
    (inheritance : ∀ i j, r j i → v j → allowed j → allowed i)
    (was : u x) (outside : ¬allowed x) : old x ↔ new x := by
  induction x using wf.induction with
  | h x ih =>
    rw [a x was, b x (sub x was)]
    have prior (j : E) (e : r j x) (vj : v j) : u j ∧ (old j ↔ new j) := by
      have no := fun ok ↦ outside (inheritance x j e vj ok)
      have uj := Classical.byContradiction fun out ↦ no (extra x j e vj out)
      exact ⟨uj, ih j e uj no⟩
    constructor
    · intro f j e vj nj
      obtain ⟨uj, eq⟩ := prior j e vj
      exact f j e uj (eq.mpr nj)
    · intro f j e uj oj
      have vj := sub j uj
      exact f j e vj ((prior j e vj).2.mp oj)

#print axioms stable

end Relay
