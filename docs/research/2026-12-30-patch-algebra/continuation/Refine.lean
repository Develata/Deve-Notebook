import Reduction

/-!
Reusing a table after a new choice separates old names. Work only with local
activity. No facts about validity, signatures or access control are inferred.
-/

namespace Refine

open ControlReduction
variable {V B I : Type} {r : V → V → Prop} {out s t : V → Prop} {v : V}

/-- Reverse search inspects outputs and all direct predecessors of reached nodes. -/
def Test (r : V → V → Prop) (out s : V → Prop) (v : V) : Prop :=
  out v ∨ ∃ w, r v w ∧ Cone r out s w

theorem localStep (z : Test r out s v) : Cone r out s v ↔ s v :=
  ⟨fun h ↦ h.1, fun sv ↦ z.elim (fun h ↦ ⟨sv, v, h, .stop v⟩) fun h ↦
    h.elim fun _ q ↦ upstream q.1 sv q.2⟩

theorem inspected (cv : Cone r out s v) : Test r out s v :=
  cv.2.elim fun _ h ↦
    Route.rec (motive := fun x y _ ↦ out y → Test r out s x)
      (fun _ ho ↦ Or.inl ho)
      (fun {_ w y} e sw tail _ ho ↦ Or.inr ⟨w, e, sw, y, ho, tail⟩) h.2 h.1

/-- A candidate may not enter a new cone through its first blocked vertex. -/
theorem back (agreement : ∀ x, Test r out s x → (s x ↔ t x))
    (h : Cone r out t v) : Cone r out s v :=
  h.2.elim fun _ q ↦
    Route.rec (r := r) (guard := t)
      (motive := fun x y _ ↦ out y → t x → Cone r out s x)
      (fun x o tx ↦ ⟨(agreement x (Or.inl o)).mpr tx, x, o, .stop x⟩)
      (fun {x w _} e tw _ ih o tx ↦
        let p := ih o tw
        upstream e ((agreement x (Or.inr ⟨w, e, p⟩)).mpr tx) p) q.2 q.1 h.1

theorem certificate :
    (∀ x, Cone r out s x ↔ Cone r out t x) ↔
      (∀ x, Test r out s x → (s x ↔ t x)) := by
  constructor
  · intro eq x ask
    have other : Test r out t x :=
      ask.imp_right fun h ↦ h.elim fun w hw ↦ ⟨w, hw.1, (eq w).mp hw.2⟩
    exact (localStep ask).symm.trans ((eq x).trans (localStep other))
  · intro ok x
    exact ⟨fun hx ↦ subset (fun w h ↦ (ok w (inspected h)).mp h.1) (again hx),
      back ok⟩

/-- At one vertex, positive rows must be missed and negative rows must be hit. -/
def Miss (block live : B → Prop) : Prop := ∀ b, live b → ¬ block b

def Fits (rows : I → B → Prop) (yes no : I → Prop) (block : B → Prop) : Prop :=
  (∀ i, yes i → Miss block (rows i)) ∧
    (∀ i, no i → ∃ b, rows i b ∧ block b)

def Possible (rows : I → B → Prop) (yes : I → Prop) (b : B) : Prop :=
  ∀ i, yes i → ¬ rows i b

variable {rows : I → B → Prop} {yes no : I → Prop} {block : B → Prop}

theorem possible (ok : Fits rows yes no block) {b : B} (h : block b) :
    Possible rows yes b :=
  fun i p ib ↦ ok.1 i p b ib h

theorem largest (ok : Fits rows yes no block) :
    Fits rows yes no (Possible rows yes) :=
  ⟨fun i p _ ib h ↦ h i p ib, fun i q ↦ (ok.2 i q).elim fun b h ↦
    ⟨b, h.1, possible ok h.2⟩⟩

def CanPass (rows : I → B → Prop) (yes no : I → Prop) (live : B → Prop) : Prop :=
  ∀ i, no i → ∃ b, rows i b ∧ Possible rows yes b ∧ ¬ live b

theorem may {live : B → Prop} :
    CanPass rows yes no live ↔ ∃ d, Fits rows yes no d ∧ Miss d live :=
  ⟨fun p ↦ ⟨fun b ↦ Possible rows yes b ∧ ¬ live b,
      ⟨fun i h _ ib hb ↦ hb.1 i h ib, p⟩, fun _ h z ↦ z.2 h⟩,
   fun h i q ↦ h.elim fun _ z ↦ (z.1.2 i q).elim fun b k ↦
     ⟨b, k.1, possible z.1 k.2, fun l ↦ z.2 b l k.2⟩⟩

/-- A target bit can be realized by exactly the choices between the two bounds. -/
theorem bit (ok : Fits rows yes no block) (live : B → Prop) (answer : Prop) :
    (∃ d, Fits rows yes no d ∧ (Miss d live ↔ answer)) ↔
      (Miss (Possible rows yes) live → answer) ∧ (answer → CanPass rows yes no live) := by
  constructor
  · rintro ⟨d, good, h⟩
    exact ⟨fun forced ↦ h.mp (fun b l z ↦ forced b l (possible good z)),
      fun a ↦ may.mpr ⟨d, good, h.mpr a⟩⟩
  · intro h
    by_cases a : answer
    · obtain ⟨d, fit, m⟩ := may.mp (h.2 a)
      exact ⟨d, fit, fun _ ↦ a, fun _ ↦ m⟩
    · exact ⟨Possible rows yes, largest ok, h.1, fun q ↦ (a q).elim⟩

/-- Vertex choices combine independently, even for overlapping names. -/
theorem interval (pos neg : V → I → Prop) (current : V → B → Prop)
    (ok : ∀ x, Fits rows (pos x) (neg x) (current x)) (live : B → Prop) (want : V → Prop) :
    (∃ d : V → B → Prop, ∀ x, Fits rows (pos x) (neg x) (d x) ∧
       (Miss (d x) live ↔ want x)) ↔
      ∀ x, (Miss (Possible rows (pos x)) live → want x) ∧
        (want x → CanPass rows (pos x) (neg x) live) :=
  ⟨fun h x ↦ h.elim fun d hd ↦ (bit (ok x) live (want x)).mp ⟨d x, hd x⟩,
   fun h ↦ Classical.axiomOfChoice fun x ↦ (bit (ok x) live (want x)).mpr (h x)⟩

#print axioms localStep
#print axioms inspected
#print axioms back
#print axioms certificate
#print axioms possible
#print axioms largest
#print axioms may
#print axioms bit
#print axioms interval

end Refine
