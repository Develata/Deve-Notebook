import Std

/-!
Edges point from child to parent. Only the placement and cycle checks are
modelled. All nodes and all possible moves are already known at this version.
-/

namespace MoveReplay

variable {V K : Type} {g h candidates : V → V → Prop}
variable {x y z : V} {bucket : V → K}

inductive Walk (edges : V → V → Prop) : V → V → Prop where
  | refl (v) : Walk edges v v
  | step {u v w} : edges u v → Walk edges v w → Walk edges u w

theorem chain (p : Walk g x y) (q : Walk g y z) : Walk g x z :=
  Walk.rec (motive := fun u v _ ↦ Walk g v z → Walk g u z)
    (fun _ rest ↦ rest) (fun e _ ih rest ↦ .step e (ih rest)) p q

theorem embed (sub : ∀ u v, g u v → h u v) (p : Walk g x y) : Walk h x y :=
  Walk.rec (motive := fun u v _ ↦ Walk h u v)
    (fun u ↦ .refl u) (fun e _ ih ↦ .step (sub _ _ e) ih) p

def Block (bucket : V → K) (k : K) (g : V → V → Prop) (x y : V) : Prop :=
  bucket x = k ∧ g x y

def Whole (bucket : V → K) (candidates : V → V → Prop) : Prop :=
  ∀ u v, Walk candidates u v → Walk candidates v u → bucket u = bucket v

/-- A return path can only use edges owned by the child’s block. -/
theorem keep (ok : Whole bucket candidates) (sub : ∀ a b, g a b → candidates a b)
    (p : Walk g y x) (q : Walk candidates x y) :
    Walk (Block bucket (bucket x) g) y x :=
  Walk.rec (edges := g)
    (motive := fun a b _ ↦ Walk candidates b a → Walk (Block bucket (bucket b) g) a b)
    (fun a _ ↦ .refl a)
    (fun {a b c} e tail ih back ↦
      .step ⟨ok a c (embed sub (.step e tail)) back, e⟩
        (ih (chain back (.step (sub a b e) (.refl b))))) p q

theorem guard (ok : Whole bucket candidates) (sub : ∀ a b, g a b → candidates a b)
    (e : candidates x y) :
    Walk (Block bucket (bucket x) g) y x ↔ Walk g y x :=
  ⟨embed (fun _ _ h ↦ h.2), fun p ↦ keep ok sub p (.step e (.refl _))⟩

/-- A zero-length return path is a self move. A successful move replaces
the child's old parent. An external parent is recorded exactly as given. -/
def put (g : V → V → Prop) (x y u v : V) : Prop :=
  (u = x ∧ ¬ Walk g y x ∧ v = y) ∨ ((u ≠ x ∨ Walk g y x) ∧ g u v)

theorem inside (ok : Whole bucket candidates) (sub : ∀ a b, g a b → candidates a b)
    (e : candidates x y) :
    put (Block bucket (bucket x) g) x y = Block bucket (bucket x) (put g x y) := by
  funext u v
  apply propext
  unfold put
  rw [guard ok sub e]
  constructor
  · rintro (⟨rfl, p, rfl⟩ | ⟨z, a, b⟩)
    · exact ⟨rfl, Or.inl ⟨rfl, p, rfl⟩⟩
    · exact ⟨a, Or.inr ⟨z, b⟩⟩
  · rintro ⟨a, h⟩
    exact h.elim Or.inl fun z ↦ Or.inr ⟨z.1, a, z.2⟩

theorem outside {k : K} (away : bucket x ≠ k) :
    Block bucket k (put g x y) = Block bucket k g := by
  funext u v
  apply propext
  constructor
  · rintro ⟨a, h⟩
    exact ⟨a, h.elim (fun e ↦ (away (e.1 ▸ a)).elim) And.right⟩
  · rintro ⟨a, h⟩
    exact ⟨a, Or.inr ⟨Or.inl (fun e ↦ away (e ▸ a)), h⟩⟩

def replay (g : V → V → Prop) : List (V × V) → V → V → Prop
  | [] => g
  | e :: es => replay (put g e.1 e.2) es

/-- Prefixes and active sublists keep the original total move order. -/
theorem split [DecidableEq K] (k : K) (ok : Whole bucket candidates)
    (es : List (V × V)) (known : ∀ e ∈ es, candidates e.1 e.2)
    (sub : ∀ a b, g a b → candidates a b) :
    replay (Block bucket k g) (es.filter fun e ↦ bucket e.1 == k) =
      Block bucket k (replay g es) := by
  induction es generalizing g with
  | nil => rfl
  | cons e es ih =>
    have allowed := known e (by simp)
    have rest : ∀ z ∈ es, candidates z.1 z.2 := fun z hz ↦ known z (List.mem_cons_of_mem _ hz)
    have next : ∀ a b, put g e.1 e.2 a b → candidates a b := by
      rintro a b (⟨rfl, _, rfl⟩ | ⟨_, h⟩)
      · exact allowed
      · exact sub a b h
    rw [replay, ← ih rest next, List.filter_cons]
    by_cases eq : bucket e.1 = k
    · subst k
      simp only [beq_self_eq_true, ite_true, replay, inside ok sub allowed]
    · simp [eq, outside (g := g) (y := e.2) eq]

#print axioms chain
#print axioms embed
#print axioms keep
#print axioms guard
#print axioms inside
#print axioms outside
#print axioms split

end MoveReplay
