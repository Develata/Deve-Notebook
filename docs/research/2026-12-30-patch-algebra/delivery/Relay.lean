import Std

/-! Sites keep originals. Only admitted originals travel. A hop requires
admission prerequisites at the destination. Direction is sender to receiver. -/
namespace Relay

variable {X P : Type} {edge : X → P → P → Prop} {dep : X → X → Prop}
  {holds : X → P → Prop}

inductive Path (e : P → P → Prop) (i : P) : P → Prop where
  | here : Path e i i
  | hop : Path e i j → e j k → Path e i k

inductive Admit (dep : X → X → Prop) (edge : X → P → P → Prop)
    (holds : X → P → Prop) : X → P → Prop where
  | kept : holds x i → (∀ y, dep y x → Admit dep edge holds y i) → Admit dep edge holds x i
  | hop : Admit dep edge holds x i → edge x i j →
      (∀ y, dep y x → Admit dep edge holds y j) → Admit dep edge holds x j

variable {x : X} {i j : P}

theorem source (h : Admit dep edge holds x j) : ∃ i, holds x i ∧ Path (edge x) i j := by
  induction h with
  | kept held _ _ => exact ⟨_, held, .here⟩
  | hop _ e _ ih _ =>
    obtain ⟨k, keep, path⟩ := ih
    exact ⟨k, keep, .hop path e⟩

theorem forward (ready : ∀ k y, dep y x → Admit dep edge holds y k)
    (held : holds x i) (path : Path (edge x) i j) : Admit dep edge holds x j := by
  induction path with
  | here => exact .kept held (ready i)
  | hop _ e ih => exact .hop ih e (ready _)

theorem cover (wf : WellFounded dep) :
    (∀ z k, Admit dep edge holds z k) ↔
    (∀ z k, ∃ l, holds z l ∧ Path (edge z) l k) := by
  constructor
  · exact fun h z k ↦ source (h z k)
  · intro origin z
    induction z using wf.induction with
    | h z ih =>
      intro k
      obtain ⟨l, hl, path⟩ := origin z k
      exact forward (fun m y hy ↦ ih y hy m) hl path

theorem connected [Nonempty P] (wf : WellFounded dep)
    (reach : ∀ z l k, Path (edge z) l k) :
    (∀ z k, Admit dep edge holds z k) ↔ (∀ z, ∃ l, holds z l) := by
  rw [cover wf]
  constructor
  · intro h z
    obtain ⟨k⟩ := ‹Nonempty P›
    obtain ⟨l, hl, _⟩ := h z k
    exact ⟨l, hl⟩
  · intro h z k
    obtain ⟨l, hl⟩ := h z
    exact ⟨l, hl, reach z l k⟩

#print axioms source
#print axioms forward
#print axioms cover
#print axioms connected

end Relay
