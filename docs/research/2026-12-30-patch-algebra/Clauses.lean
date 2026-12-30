import Std

/-!
# Canonical form for queries that cancel only named old undos

An admissible query selects some undo names. Its selection must be contained in
the allowed region and must meet every clause. The constantly hidden case is separate.
-/

namespace PatchClauses

variable {ι : Type}

/-- A predicate represents a set of names. -/
abbrev Region (ι : Type) := ι → Prop

/-- Inclusion of regions. -/
def Sub (a b : Region ι) : Prop := ∀ i, a i → b i

/-- Intersection has a witness. -/
def Meets (a b : Region ι) : Prop := ∃ i, a i ∧ b i

/-- Only nonempty, irredundant clauses within the allowed region remain. -/
structure Form (ι : Type) where
  allowed : Region ι
  clause : Region ι → Prop
  inside : ∀ c, clause c → Sub c allowed
  nonempty : ∀ c, clause c → ∃ i, c i
  minimal : ∀ c d, clause c → clause d → Sub d c → Sub c d

/-- The observable visibility predicate. -/
def accepts (w : Region ι) (family : Region ι → Prop) (y : Region ι) : Prop :=
  Sub y w ∧ ∀ c, family c → Meets c y

/-- Interpret a normalized nonzero form. -/
def success (g : Form ι) := accepts g.allowed g.clause

/-- Each allowed name occurs in some successful selection. -/
def occurs (f : Region ι → Prop) : Region ι := fun i ↦ ∃ y, f y ∧ y i

/-- A set meeting all successful selections. -/
def hits (f : Region ι → Prop) (z : Region ι) : Prop :=
  ∀ y, f y → Meets z y

/-- Inclusion-minimal sets meeting all successful selections. -/
def minHits (f : Region ι → Prop) (z : Region ι) : Prop :=
  hits f z ∧ ∀ d, hits f d → Sub d z → Sub z d

/-- Selecting the entire allowed region succeeds. -/
theorem maximum (g : Form ι) : success g g.allowed :=
  ⟨fun _ h ↦ h,
    fun c hc ↦ (g.nonempty c hc).elim fun i hi ↦ ⟨i, hi, g.inside c hc i hi⟩⟩

/-- The response determines the full allowed region. -/
theorem recoverAllowed (g : Form ι) : g.allowed = occurs (success g) :=
  funext fun i ↦ propext
    ⟨fun h ↦ ⟨g.allowed, maximum g, h⟩, fun h ↦ h.elim fun _ hy ↦ hy.1.1 i hy.2⟩

/-- Any set meeting every success contains a clause.
Otherwise the allowed names outside this set form a disjoint successful query. -/
theorem containsClause (g : Form ι) (z : Region ι) (hz : hits (success g) z) :
    ∃ c, g.clause c ∧ Sub c z :=
  Classical.byContradiction fun no ↦
    let y : Region ι := fun i ↦ g.allowed i ∧ ¬ z i
    let hy : success g y :=
      ⟨fun _ h ↦ h.1,
       fun c hc ↦ Classical.byContradiction fun miss ↦
        no ⟨c, hc, fun i hi ↦ Classical.byContradiction fun out ↦
          miss ⟨i, hi, g.inside c hc i hi, out⟩⟩⟩
    (hz y hy).elim fun _ p ↦ p.2.2 p.1

/-- A set is a retained clause exactly when it is a minimal hitting set of successes. -/
theorem recoverClauses (g : Form ι) : g.clause = minHits (success g) :=
  funext fun c ↦ propext
    ⟨fun hc ↦
      ⟨fun _ hs ↦ hs.2 c hc,
       fun d hit dc ↦ (containsClause g d hit).elim fun b hb ↦
        let cb := g.minimal c b hc hb.1 (fun i hi ↦ dc i (hb.2 i hi))
        fun i hi ↦ hb.2 i (cb i hi)⟩,
     fun h ↦ (containsClause g c h.1).elim fun b hb ↦
       let cb := h.2 b (fun _ hs ↦ hs.2 b hb.1) hb.2
       let eq : b = c := funext fun i ↦ propext ⟨hb.2 i, cb i⟩
       Eq.mp (congrArg g.clause eq) hb.1⟩

/-- Normalized nonzero forms are complete invariants of query responses. -/
theorem canonical (g h : Form ι) :
    success g = success h ↔ g.allowed = h.allowed ∧ g.clause = h.clause :=
  ⟨fun e ↦
    ⟨(recoverAllowed g).trans ((congrArg occurs e).trans (recoverAllowed h).symm),
     (recoverClauses g).trans ((congrArg minHits e).trans (recoverClauses h).symm)⟩,
   fun e ↦
     let he : accepts g.allowed g.clause = accepts h.allowed h.clause :=
       congr (congrArg accepts e.1) e.2
     he⟩

#print axioms maximum
#print axioms recoverAllowed
#print axioms containsClause
#print axioms recoverClauses
#print axioms canonical

end PatchClauses
