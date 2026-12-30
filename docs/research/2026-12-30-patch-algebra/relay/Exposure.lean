import Std

/-!
Logical part of the joint-exposure construction. Vertices name independent
decisions. An edge names the deletion keys covering one proposal character.
-/
namespace Exposure

variable {I : Type}
abbrev Cut (I : Type) := I → Prop
abbrev Family (I : Type) := Cut I → Prop

def Sub (a b : Cut I) := ∀ i, a i → b i

def Alarm (f : Family I) (s : Cut I) := ∃ a, f a ∧ Sub a s

def Visible (a s : Cut I) := ¬∃ i, a i ∧ ¬s i

def Antichain (f : Family I) := ∀ a b, f a → f b → Sub a b → Sub b a

def First (p : Family I) (s : Cut I) := p s ∧ ∀ t, p t → Sub t s → Sub s t

theorem visible (a s : Cut I) : Visible a s ↔ Sub a s :=
  ⟨fun h i hi ↦ Classical.byContradiction fun out ↦ h ⟨i, hi, out⟩,
   fun h ⟨i, hi, out⟩ ↦ out (h i hi)⟩

#print axioms visible

theorem realizes (f : Family I) (s : Cut I) :
    (∃ a, f a ∧ Visible a s) ↔ Alarm f s :=
  ⟨fun ⟨a, ha, v⟩ ↦ ⟨a, ha, (visible a s).mp v⟩,
   fun ⟨a, ha, v⟩ ↦ ⟨a, ha, (visible a s).mpr v⟩⟩

#print axioms realizes

theorem minimal {f : Family I} (thin : Antichain f) (s : Cut I) :
    First (Alarm f) s ↔ f s := by
  constructor
  · rintro ⟨⟨a, ha, le⟩, small⟩
    have back := small a ⟨a, ha, fun _ h ↦ h⟩ le
    have eq : a = s := funext fun i ↦ propext ⟨le i, back i⟩
    exact eq ▸ ha
  · intro hs
    refine ⟨⟨s, hs, fun _ h ↦ h⟩, ?_⟩
    rintro t ⟨a, ha, at'⟩ ts
    have sa := thin a s ha hs (fun i h ↦ ts i (at' i h))
    exact fun i h ↦ at' i (sa i h)

#print axioms minimal

theorem separate {f g : Family I} (hf : Antichain f) (hg : Antichain g)
    (eq : ∀ s, Alarm f s ↔ Alarm g s) : f = g := by
  have same : Alarm f = Alarm g := funext fun s ↦ propext (eq s)
  funext s
  rw [← minimal hf, ← minimal hg, same]

#print axioms separate

theorem hold (f : Family I) (v h : Cut I) :
    ¬Alarm f (fun i ↦ v i ∧ ¬h i) ↔
    ∀ a, f a → Sub a v → ∃ i, a i ∧ h i := by
  constructor
  · intro no a ha av
    refine Classical.byContradiction fun missed ↦ ?_
    exact no ⟨a, ha, fun i hi ↦ ⟨av i hi, fun hit ↦ missed ⟨i, hi, hit⟩⟩⟩
  · rintro all ⟨a, ha, sub⟩
    obtain ⟨i, hi, hit⟩ := all a ha (fun i ai ↦ (sub i ai).1)
    exact (sub i hi).2 hit

#print axioms hold

theorem noBound {a s : Cut I} (strict : ∃ i, a i ∧ ¬s i) :
    ¬Alarm (fun t ↦ t = a) s ∧ Alarm (fun t ↦ t = a) a := by
  obtain ⟨i, yes, no⟩ := strict
  exact ⟨fun ⟨t, eq, sub⟩ ↦ no (sub i (eq.symm ▸ yes)), a, rfl, fun _ h ↦ h⟩

#print axioms noBound

-- For general histories, p already includes the admissibility of the cut.
-- Only actual p-cuts need be well-founded by strict inclusion.
def Less (p : Family I) (a b : Cut I) := p a ∧ Sub a b ∧ ¬Sub b a

theorem prefixRisk {p : Family I} (wf : WellFounded (Less p)) (s : Cut I) :
    Alarm p s ↔ Alarm (First p) s := by
  constructor
  · rintro ⟨a, ha, asub⟩
    induction a using wf.induction with
    | h a ih =>
      by_cases first : First p a
      · exact ⟨a, first, asub⟩
      refine Classical.byContradiction fun no ↦ first ⟨ha, ?_⟩
      intro b hb ba
      refine Classical.byContradiction fun ab ↦ ?_
      exact no (ih b ⟨hb, ba, ab⟩ hb (fun i bi ↦ asub i (ba i bi)))
  · rintro ⟨a, first, sub⟩
    exact ⟨a, first.1, sub⟩

#print axioms prefixRisk

theorem unsafeJoin {a b : Cut I} {p : Family I}
    (ha : ¬p a) (hb : ¬p b) (join : p (fun i ↦ a i ∨ b i)) :
    ¬(∀ u v, ¬p u → ¬p v → ¬p (fun i ↦ u i ∨ v i)) :=
  fun safe ↦ safe a b ha hb join

#print axioms unsafeJoin

end Exposure
