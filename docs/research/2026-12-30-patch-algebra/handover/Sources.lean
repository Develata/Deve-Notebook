import Std

/-!
One finite document and immutable parent/reach relations. V includes events
a device has already compacted. C denotes its retained start. The proofs
only need an inclusion-minimal offered start, supplied by finite choice.
-/
namespace Sources

variable {I E : Type}

structure Family (I E : Type) where
  V : I → E → Prop
  C : I → E → Prop
  older : E → E → Prop
  touch : E → E → Prop
  held : ∀ i x, C i x → V i x
  down : ∀ i x y, C i x → older y x → C i y
  safe : ∀ i x, V i x → ¬C i x → ∀ y, C i y → older y x ∧ ¬touch x y

variable (f : Family I E)

def Has (x : E) := ∃ i, f.V i x
def Original (x : E) := ∃ i, f.V i x ∧ ¬f.C i x
def Missing (x : E) := Has f x ∧ ¬Original f x
def Minimal (r : I) :=
  ∀ j, (∀ x, f.C j x → f.C r x) → ∀ x, f.C r x → f.C j x
def Everywhere := ∀ x, Missing f x → ∀ i, f.C i x

structure Works (s : E → Prop) : Prop where
  inAll : ∀ i x, s x → f.C i x
  cover : ∀ x, Has f x → ¬s x → Original f x
  down : ∀ x y, s x → f.older y x → s y
  safe : ∀ x, Has f x → ¬s x → ∀ y, s y → f.older y x ∧ ¬f.touch x y

/-- An original in a minimal start would force its provider's start
to lie strictly below that minimal one. -/
theorem forced (r : I) (m : Minimal f r) (x : E) (a : f.C r x) : Missing f x :=
  ⟨⟨r, f.held r x a⟩, fun ⟨j, has, outside⟩ ↦
    outside (m j (fun y b ↦ f.down r x y a (f.safe j x has outside y b).1) x a)⟩

/-- Every feasible common start has exactly the same membership. -/
theorem unique (s : E → Prop) (w : Works f s) (r : I) [DecidablePred s] (x : E) :
    s x ↔ Missing f x :=
  ⟨fun h ↦ ⟨⟨r, f.held r x (w.inAll r x h)⟩,
      fun ⟨j, _, n⟩ ↦ n (w.inAll j x h)⟩,
   fun h ↦ if a : s x then a else (h.2 (w.cover x h.1 a)).elim⟩

/-- With a minimal offer, the missing-event test is necessary and sufficient. -/
theorem offered (r : I) (m : Minimal f r)
    [DecidablePred (f.C r)] [DecidablePred (Original f)] :
    Everywhere f ↔ Works f (f.C r) :=
  ⟨fun h ↦
    let incl := fun i x a ↦ h x (forced f r m x a) i
    let cover : ∀ x, Has f x → ¬f.C r x → Original f x :=
      fun x v n ↦ if o : Original f x then o else (n (h x ⟨v, o⟩ r)).elim
    ⟨incl, cover, f.down r, fun x v n y b ↦
      let ⟨i, a, out⟩ := cover x v n
      f.safe i x a out y (incl i y b)⟩,
   fun w x a i ↦ w.inAll i x ((unique f _ w r x).mpr a)⟩

#print axioms forced
#print axioms unique
#print axioms offered

/-- If an event is missing everywhere, each store that has it must have
deleted it. This propagates along an edge from i to j when C_i ⊆ V_j. -/
theorem carry [∀ i, DecidablePred (f.C i)] {x : E} (a : Missing f x)
    (j : I) (b : f.V j x) : f.C j x :=
  if h : f.C j x then h else (a.2 ⟨j, b, h⟩).elim

theorem hub (d : I) [∀ i, DecidablePred (f.C i)]
    (toHub : ∀ i x, f.C i x → f.V d x)
    (fromHub : ∀ j x, f.C d x → f.V j x) : Everywhere f :=
  fun x a j ↦
    let ⟨i, b⟩ := a.1
    let c := carry f a d (toHub i x (carry f a i b))
    carry f a j (fromHub j x c)

/-- For a single receiver with a fixed target, consider only already
certified eligible starts. The greatest one decides existence, not cost. -/
theorem partialReplay (target available : E → Prop) (eligible : (E → Prop) → Prop)
    (top : E → Prop) [DecidablePred top] [DecidablePred available] (member : eligible top)
    (greatest : ∀ s, eligible s → ∀ x, s x → top x) :
    (∃ s, eligible s ∧ ∀ x, target x → ¬s x → available x) ↔
    ∀ x, target x → ¬available x → top x :=
  ⟨fun ⟨s, ok, cover⟩ x a n ↦
     if h : top x then h else (n (cover x a (fun b ↦ h (greatest s ok x b)))).elim,
   fun h ↦ ⟨top, member, fun x a out ↦
     if b : available x then b else (out (h x a b)).elim⟩⟩

#print axioms carry
#print axioms hub
#print axioms partialReplay

/-- Implications of partial evidence for one frozen visibility question.
Only here, undecided window bits can vary independently. -/
def Agrees (known value possible : E → Prop) :=
  ∀ x, known x → (value x ↔ possible x)

def Shows (past value : E → Prop) := ∃ x, past x ∧ value x

theorem positive (past known value : E → Prop) :
    (∀ p, Agrees known value p → Shows past p) ↔
    (∃ x, past x ∧ known x ∧ value x) :=
  ⟨fun all ↦ all (fun x ↦ known x ∧ value x)
      (fun _ k ↦ ⟨fun a ↦ ⟨k, a⟩, fun a ↦ a.2⟩),
   fun ⟨x, h, k, a⟩ _ eq ↦ ⟨x, h, (eq x k).mp a⟩⟩

theorem negative (past known value : E → Prop) [DecidablePred known] :
    (∀ p, Agrees known value p → ¬Shows past p) ↔
    (∀ x, past x → known x ∧ ¬value x) :=
  ⟨fun all x h ↦
     let no := all (fun y ↦ ¬known y ∨ value y)
       (fun _ k ↦ ⟨Or.inr, fun a ↦ a.elim (fun n ↦ (n k).elim) id⟩)
     ⟨if k : known x then k else (no ⟨x, h, .inl k⟩).elim, fun a ↦ no ⟨x, h, .inr a⟩⟩,
   fun full _ eq ⟨x, h, a⟩ ↦ (full x h).2 ((eq x (full x h).1).mpr a)⟩

#print axioms positive
#print axioms negative

end Sources
