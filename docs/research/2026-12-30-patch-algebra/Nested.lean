import Std

/-!
Checks for the nested fork study. Edges go from a decision to its older input.
A price is only the inherited undo level. Grant scope, identity, ADOPT and
revocation are independent conditions. A denotes ActorIds, never signing keys.
-/
namespace Nested

variable {E A : Type}

/-- A finite path, including its starting point. -/
inductive Path (p : E → E → Prop) : E → E → Prop where
  | here (x : E) : Path p x x
  | step {x y z : E} : p x y → Path p y z → Path p x z

/-- A path out of the old target cannot pass through a previously
published input. The charge relation may add same-origin jumps. -/
theorem retained (d q : E → E → Prop) (main b : E → Prop)
    (closed : ∀ x y, b x → d x y → b y)
    (carry : ∀ x y, ¬main x → ¬main y → d x y → q x y)
    {s t : E} (path : Path d s t) (fresh : ¬b t)
    (seen : ∀ u, Path d s u → main u → b u) :
    ¬b s ∧ ¬main s ∧ Path q s t :=
  match path with
  | .here x => ⟨fresh, fun h ↦ fresh (seen x (.here x) h), .here x⟩
  | .step (x := x) (y := y) edge rest =>
    let tail := retained d q main b closed carry rest fresh
      (fun u p ↦ seen u (.step edge p))
    let outside : ¬b x := fun hx ↦ tail.1 (closed x y hx edge)
    let off : ¬main x := fun h ↦ outside (seen x (.here x) h)
    ⟨outside, off, .step (carry x y off tail.2.1 edge) tail.2.2⟩

#print axioms retained

/-- Exactly the summaries of a family of crossing controls. -/
inductive Need (A : Type) where
  | free
  | own (a : A)
  | any

/-- high implies low. low means at least OWN. -/
def Pass (a : A) (low high : Prop) : Need A → Prop
  | .free => True
  | .own x => (a = x ∧ low) ∨ high
  | .any => high

def pair (x y : A) (d : Decidable (x = y)) : Need A :=
  match d with
  | isTrue _ => .own x
  | isFalse _ => .any

def join [DecidableEq A] (x y : Need A) : Need A :=
  match x with
  | .free => y
  | .any => .any
  | .own u =>
    match y with
    | .free => .own u
    | .own v => pair u v (inferInstance)
    | .any => .any

theorem pairExact (a x y : A) (lo hi : Prop) (d : Decidable (x = y)) :
    Pass a lo hi (pair x y d) ↔ Pass a lo hi (.own x) ∧ Pass a lo hi (.own y) :=
  match d with
  | isTrue h =>
    ⟨fun p ↦ ⟨p, h ▸ (show Pass a lo hi (.own x) from p)⟩, fun p ↦ p.1⟩
  | isFalse ne =>
    ⟨fun p ↦ ⟨Or.inr p, Or.inr p⟩, fun p ↦
      Or.elim p.1 (fun r ↦ Or.elim p.2
        (fun s ↦ (ne (r.1.symm.trans s.1)).elim) id) id⟩

#print axioms pairExact

/-- Combining summaries is exact for every actor, including a later reviewer. -/
theorem joinExact [DecidableEq A] (a : A) (lo hi : Prop) (x y : Need A) :
    Pass a lo hi (join x y) ↔ Pass a lo hi x ∧ Pass a lo hi y :=
  match x, y with
  | .free, _ => ⟨fun h ↦ ⟨trivial, h⟩, And.right⟩
  | .own _, .free => ⟨fun h ↦ ⟨h, trivial⟩, And.left⟩
  | .own u, .own v => pairExact a u v lo hi _
  | .own _, .any => ⟨fun h ↦ ⟨Or.inr h, h⟩, And.right⟩
  | .any, .free => ⟨fun h ↦ ⟨h, trivial⟩, And.left⟩
  | .any, .own _ => ⟨fun h ↦ ⟨h, Or.inr h⟩, And.left⟩
  | .any, .any => ⟨fun h ↦ ⟨h, h⟩, And.left⟩

/-- Duplicate entries and the order of a traversal cannot affect grant checks. -/
theorem foldExact [DecidableEq A] (a : A) (lo hi : Prop) (xs : List (Need A)) :
    Pass a lo hi (xs.foldr join .free) ↔ ∀ x ∈ xs, Pass a lo hi x :=
  match xs with
  | [] => ⟨fun _ _ h ↦ (List.not_mem_nil h).elim, fun _ ↦ trivial⟩
  | y :: ys =>
    (joinExact a lo hi y _).trans
      ⟨fun p x h ↦ match h with
          | .head _ => p.1
          | .tail _ m => (foldExact a lo hi ys).mp p.2 x m,
       fun p ↦ ⟨p y (.head ys), (foldExact a lo hi ys).mpr
          (fun x h ↦ p x (.tail y h))⟩⟩

#print axioms joinExact
#print axioms foldExact

/-- Two distinct singleton authors cannot be coalesced just because one
particular approver would currently require ANY for both. -/
theorem distinguish {a b : A} (hne : a ≠ b) :
    Pass a True False (.own a) ∧ ¬ Pass a True False (.own b) :=
  ⟨Or.inl ⟨rfl, trivial⟩, fun h ↦ h.elim (fun e ↦ hne e.1) id⟩

/-- If at least one actor exists and each actor can be queried at levels
zero and OWN, no two distinct tags are observationally equivalent. -/
theorem faithful (w : A) (x y : Need A)
    (same : ∀ a : A, ∀ low : Prop, Pass a low False x ↔ Pass a low False y) :
    x = y :=
  match x, y with
  | .free, .free | .any, .any => rfl
  | .free, .own _ => (((same w False).mp trivial).elim (fun p ↦ p.2) id).elim
  | .own _, .free => (((same w False).mpr trivial).elim (fun p ↦ p.2) id).elim
  | .free, .any => False.elim ((same w False).mp trivial)
  | .any, .free => False.elim ((same w False).mpr trivial)
  | .own a, .any => False.elim ((same a True).mp (.inl ⟨rfl, trivial⟩))
  | .any, .own a => False.elim ((same a True).mpr (.inl ⟨rfl, trivial⟩))
  | .own a, .own _ =>
    ((same a True).mp (.inl ⟨rfl, trivial⟩)).elim
      (fun e ↦ congrArg Need.own e.1) False.elim

/-- Orders here are already transitive. Only decisions for this exact
piece in the chosen version may displace one another. -/
def Maximal (before : E → E → Prop) (decides : E → Prop) (x : E) : Prop :=
  decides x ∧ ∀ y, decides y → ¬ before x y

/-- If every MAIN approval signs a data base containing all known MAIN
approvals, evidence cannot break ties between data-concurrent decisions. -/
theorem aligned (data evidence : E → E → Prop) (main decides : E → Prop)
    (included : ∀ x y, data x y → evidence x y)
    (reviewed : ∀ x y, main x → main y → evidence x y → data x y)
    (valid : ∀ x, decides x → main x) (x : E) :
    Maximal data decides x ↔ Maximal evidence decides x :=
  ⟨fun h ↦ ⟨h.1, fun y hy e ↦ h.2 y hy (reviewed x y (valid x h.1) (valid y hy) e)⟩,
   fun h ↦ ⟨h.1, fun y hy d ↦ h.2 y hy (included x y d)⟩⟩

/-- Effective controls are recomputed on each membership set using the
same immutable targeting relation. A refusal is itself a control. -/
def Solves (targets : E → E → Prop) (inside acts : E → Prop) : Prop :=
  ∀ r, acts r ↔ inside r ∧ ∀ c, targets c r → ¬acts c

/-- An unrelated approval cannot erase a refusal. Following *all* possible
cancellers backwards from the refusal suffices, even when an old control
becomes effective again. The order is well founded on a finite input DAG. -/
theorem cone (t : E → E → Prop) (wf : WellFounded t) (u v a b : E → Prop)
    (first : Solves t u a) (second : Solves t v b) (r : E) :
    (∀ z, Path (fun x y ↦ t y x) r z → (u z ↔ v z)) → (a r ↔ b r) :=
  wf.induction (C := fun x ↦
    (∀ z, Path (fun i j ↦ t j i) x z → (u z ↔ v z)) → (a x ↔ b x))
    r fun x ih same ↦
      let child : ∀ y, t y x → (a y ↔ b y) :=
        fun y e ↦ ih y e (fun z p ↦ same z (.step e p))
      (first x).trans (Iff.trans
        ⟨fun h ↦ ⟨(same x (.here x)).mp h.1, fun y e act ↦ h.2 y e ((child y e).mpr act)⟩,
         fun h ↦ ⟨(same x (.here x)).mpr h.1, fun y e act ↦ h.2 y e ((child y e).mp act)⟩⟩
        (second x).symm)

#print axioms distinguish
#print axioms faithful
#print axioms aligned
#print axioms cone
end Nested
