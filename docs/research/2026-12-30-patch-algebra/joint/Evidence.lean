import Std

/-!
An event is marked if one fixed character was visible immediately before
or after it. Observations are exact ORs over known sets of events. These
lemmas make no statement about physical delivery or authorized actions.
-/
namespace Evidence
variable {E : Type}

abbrev Region (E : Type) := E → Prop
abbrev Ranges (E : Type) := Region E → Prop

def Inside (a b : Region E) := ∀ e, a e → b e
def Hit (a x : Region E) := ∃ e, a e ∧ x e
def Rem (n a : Region E) : Region E := fun e ↦ a e ∧ ¬n e

/-- n is the union of the negative observations. Each range in f had a hit. -/
def Fits (n : Region E) (f : Ranges E) (x : Region E) :=
  (∀ e, x e → ¬n e) ∧ ∀ a, f a → Hit a x

def Viable (n : Region E) (f : Ranges E) := ∀ a, f a → ∃ e, a e ∧ ¬n e
def Cert (n : Region E) (f : Ranges E) (p : Region E) :=
  ∃ a, f a ∧ Inside (Rem n a) p

variable (n : Region E) (f : Ranges E) (p : Region E)

/-- The set of all points not ruled out is itself a model, if any model exists. -/
theorem feasible : (∃ x, Fits n f x) ↔ Viable n f :=
  ⟨fun ⟨_, avoid, hits⟩ a ha ↦
    let ⟨e, he, mark⟩ := hits a ha
    ⟨e, he, avoid e mark⟩,
   fun ok ↦ ⟨fun e ↦ ¬n e, fun _ h ↦ h, ok⟩⟩

theorem forcedNo [DecidablePred n] (ok : Viable n f) :
    (∀ x, Fits n f x → ¬Hit p x) ↔ Inside p n :=
  ⟨fun no e hp ↦
    if h : n e then h else
      (no (fun j ↦ ¬n j) ⟨fun _ b ↦ b, ok⟩ ⟨e, hp, h⟩).elim,
   fun sub _ fit ⟨e, hp, mark⟩ ↦ fit.1 e mark (sub e hp)⟩

/-- Finite search supplies the decisions. If inconsistent, both universal
answers may be vacuous, so a consumer must check feasibility separately. -/
theorem forcedYes [DecidablePred p] [Decidable (Cert n f p)]
    (test : ∀ a, Decidable (∃ e, Rem n a e ∧ ¬p e)) :
    (∀ x, Fits n f x → Hit p x) ↔ Cert n f p :=
  ⟨fun yes ↦
    if witness : Cert n f p then witness else
      let x := fun e ↦ ¬n e ∧ ¬p e
      let hits : ∀ a, f a → Hit a x := fun a ha ↦
        letI := test a
        if h : ∃ e, Rem n a e ∧ ¬p e then
          let ⟨e, pair, outside⟩ := h
          ⟨e, pair.1, pair.2, outside⟩
        else
          (witness ⟨a, ha, fun e rem ↦
            if hp : p e then hp else (h ⟨e, rem, hp⟩).elim⟩).elim
      let ⟨_, hp, mark⟩ := yes x ⟨fun _ h ↦ h.1, hits⟩
      (mark.2 hp).elim,
   fun ⟨a, ha, sub⟩ _ fit ↦
    let ⟨e, he, mark⟩ := fit.2 a ha
    ⟨e, sub e ⟨he, fit.1 e mark⟩, mark⟩⟩

#print axioms feasible
#print axioms forcedNo
#print axioms forcedYes

/-- Keep a cofinal subfamily under reverse inclusion. Finite inclusion-minima
have this property. The retained sets need no identifiers for this lemma. -/
theorem reduce (keep : Ranges E)
    (origin : ∀ r, keep r → ∃ a, f a ∧ Inside (Rem n a) r)
    (small : ∀ a, f a → ∃ r, keep r ∧ Inside r (Rem n a)) (x : Region E) :
    Fits n f x ↔ Fits n keep x :=
  ⟨fun fit ↦ ⟨fit.1, fun r hr ↦
    let ⟨a, ha, sub⟩ := origin r hr
    let ⟨e, he, mark⟩ := fit.2 a ha
    ⟨e, sub e ⟨he, fit.1 e mark⟩, mark⟩⟩,
   fun fit ↦ ⟨fit.1, fun a ha ↦
    let ⟨r, hr, sub⟩ := small a ha
    let ⟨e, he, mark⟩ := fit.2 r hr
    ⟨e, (sub e he).1, mark⟩⟩⟩

theorem merge (m : Region E) (g : Ranges E) (x : Region E) :
    Fits (fun e ↦ n e ∨ m e) (fun a ↦ f a ∨ g a) x ↔ Fits n f x ∧ Fits m g x :=
  ⟨fun ⟨avoid, hits⟩ ↦
    ⟨⟨fun e h k ↦ avoid e h (.inl k), fun a h ↦ hits a (.inl h)⟩,
     ⟨fun e h k ↦ avoid e h (.inr k), fun a h ↦ hits a (.inr h)⟩⟩,
   fun ⟨l, r⟩ ↦
    ⟨fun e h k ↦ k.elim (l.1 e h) (r.1 e h), fun a h ↦ h.elim (l.2 a) (r.2 a)⟩⟩

/-- A future complete point test distinguishes any two different sets of
possible worlds when a contradiction is an observable outcome. -/
theorem separate (x : Region E) :
    Fits n f x ↔ ∃ y, Fits n f y ∧ ∀ e, y e ↔ x e :=
  ⟨fun h ↦ ⟨x, h, fun _ ↦ Iff.rfl⟩,
   fun ⟨_, h, eq⟩ ↦ ⟨fun e mark ↦ h.1 e ((eq e).mpr mark), fun a ha ↦
    let ⟨e, he, mark⟩ := h.2 a ha
    ⟨e, he, (eq e).mp mark⟩⟩⟩

#print axioms reduce
#print axioms merge
#print axioms separate

variable (le : E → E → Prop)

def Closed (a : Region E) := ∀ x y, a y → le x y → a x
def Lower (a : Region E) : Region E := fun x ↦ ∃ y, a y ∧ le x y
def Upper (a : Region E) : Region E := fun x ↦ ∃ y, a y ∧ le y x

/-- A negative ideal can be read from negative principal queries. -/
theorem negativeHead (refl : ∀ e, le e e) (down : Closed le n) (e : E) :
    Inside (fun x ↦ le x e) n ↔ n e :=
  ⟨fun sub ↦ sub e (refl e), fun h x hx ↦ down x e h hx⟩

/-- Closing a residual downward and removing the same negatives restores it. -/
theorem restore (refl : ∀ e, le e e) (a : Region E) (down : Closed le a) (e : E) :
    Rem n (Lower le (Rem n a)) e ↔ Rem n a e :=
  ⟨fun ⟨⟨y, h, d⟩, outside⟩ ↦ ⟨down e y h.1 d, outside⟩,
   fun h ↦ ⟨⟨e, h, refl e⟩, h.2⟩⟩

/-- Downward closure reflects inclusion on residuals of ideals. -/
theorem reflect (refl : ∀ e, le e e) (a b : Region E) (down : Closed le b)
    (sub : Inside (Lower le (Rem n a)) (Lower le (Rem n b))) :
    Inside (Rem n a) (Rem n b) :=
  fun e h ↦ (restore n le refl b down e).mp ⟨sub e ⟨e, h, refl e⟩, h.2⟩

/-- All positive observations are exact pasts of individual heads. -/
def Principal (h : Region E) : Ranges E :=
  fun a ↦ ∃ y, h y ∧ ∀ x, a x ↔ le x y

theorem headOK (refl : ∀ e, le e e) (down : Closed le n) (h : Region E) :
    Viable n (Principal le h) ↔ ¬Hit n (Upper le h) :=
  ⟨fun ok ⟨x, hx, y, hy, yx⟩ ↦
    let ⟨z, zy, out⟩ := ok (fun z ↦ le z y) ⟨y, hy, fun _ ↦ Iff.rfl⟩
    out (down z y (down y x hx yx) zy),
   fun dis _ ⟨y, hy, eq⟩ ↦
    ⟨y, (eq y).mpr (refl y), fun k ↦ dis ⟨y, k, y, hy, refl y⟩⟩⟩

theorem headYes (refl : ∀ e, le e e) (down : Closed le p) (h : Region E)
    (dis : ¬Hit n (Upper le h)) :
    Cert n (Principal le h) p ↔ Hit p (Upper le h) :=
  ⟨fun ⟨_, ⟨y, hy, eq⟩, sub⟩ ↦
    let up : Upper le h y := ⟨y, hy, refl y⟩
    ⟨y, sub y ⟨(eq y).mpr (refl y), fun k ↦ dis ⟨y, k, up⟩⟩, up⟩,
   fun ⟨x, hx, y, hy, yx⟩ ↦
    ⟨fun z ↦ le z y, ⟨y, hy, fun _ ↦ Iff.rfl⟩, fun z a ↦ down z y (down y x hx yx) a.1⟩⟩

#print axioms negativeHead
#print axioms restore
#print axioms reflect
#print axioms headOK
#print axioms headYes

/-- A frozen retrieval goal. Only a verified record exposes its direct dependencies.
Terminal facts have no outgoing edges in this fixed graph. -/
inductive Need (roots held : Region E) (edge : E → E → Prop) : E → Prop
  | start {x} : roots x → Need roots held edge x
  | follow {x y} : Need roots held edge x → held x → edge x y → Need roots held edge y

/-- Adding records cannot hide a previously exposed dependency. -/
theorem discover {roots a b : Region E} {edge : E → E → Prop}
    (more : Inside a b) : Inside (Need roots a edge) (Need roots b edge) := by
  intro x h
  induction h with
  | start r => exact .start r
  | follow _ haveX e ih => exact .follow ih (more _ haveX) e

/-- The exposed frontier is empty exactly when every reachable record is
available. This says nothing about the verdict returned by the ledger. -/
theorem full (roots held : Region E) (edge : E → E → Prop) :
    Inside (Need roots held edge) held ↔ Inside (Need roots (fun _ ↦ True) edge) held := by
  constructor
  · intro ready x h
    apply ready x
    induction h with
    | start r => exact .start r
    | follow _ _ e ih => exact .follow ih (ready _ ih) e
  · exact fun all x h ↦ all x (discover (fun _ _ ↦ True.intro) x h)

#print axioms discover
#print axioms full

/- Arbitrary correlated legal histories. A fact includes its predicted
value, so "forced" also describes negative reports. -/
section Questions
variable {W A : Type}

def Match (truth : A → W → Prop) (claims : A → Prop) (w : W) :=
  ∀ a, claims a → truth a w

def Forced (truth : A → W → Prop) (claims : A → Prop) (a : A) :=
  ∀ w, Match truth claims w → truth a w

/-- When every current claim is itself queryable, all forced answers
characterize the feasible worlds, without assuming independent bits. -/
theorem answers (truth : A → W → Prop) (c d : A → Prop) :
    (∀ a, Forced truth c a ↔ Forced truth d a) ↔
    (∀ w, Match truth c w ↔ Match truth d w) :=
  ⟨fun eq w ↦
    ⟨fun wc a ha ↦ (eq a).mpr (fun _ wd ↦ wd a ha) w wc,
     fun wd a ha ↦ (eq a).mp (fun _ wc ↦ wc a ha) w wd⟩,
   fun eq _ ↦
    ⟨fun h w wd ↦ h w ((eq w).mpr wd), fun h w wc ↦ h w ((eq w).mp wc)⟩⟩

/-- A family of future observations need not distinguish every history.
Its possible joint answer vectors, unlike their individual marginals, are
stable under filtering by another observation from that family. -/
def Patterns {B : Type} (read : W → B) (valid : W → Prop) (b : B) :=
  ∃ w, valid w ∧ read w = b

theorem update {B : Type} (read : W → B) (valid : W → Prop) (accept : B → Prop) (b : B) :
    Patterns read (fun w ↦ valid w ∧ accept (read w)) b ↔ Patterns read valid b ∧ accept b :=
  ⟨fun ⟨w, ⟨hw, ok⟩, eq⟩ ↦ ⟨⟨w, hw, eq⟩, eq ▸ ok⟩,
   fun ⟨⟨w, hw, eq⟩, ok⟩ ↦ ⟨w, ⟨hw, eq.symm ▸ ok⟩, eq⟩⟩

#print axioms answers
#print axioms update
end Questions

/-- A fixed positive range forces a hit precisely when its portion outside
the query is covered by negative evidence. -/
theorem certificate [DecidablePred p] [DecidablePred n] (a : Region E) :
    Inside (Rem n a) p ↔ Inside (Rem p a) n :=
  ⟨fun yes e rest ↦ if h : n e then h else (rest.2 (yes e ⟨rest.1, h⟩)).elim,
   fun no e rest ↦ if h : p e then h else (rest.2 (no e ⟨rest.1, h⟩)).elim⟩

#print axioms certificate
end Evidence
