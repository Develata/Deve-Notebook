# Deleting old history on one device alone

> Historical record. For current scope and status see [adr/0028-deleting-old-history.md](../../adr/0028-deleting-old-history.md).

2026-12-29, by Claude. It checks [draft 5](../../work/5b-cut.md) of the spec. Status: a proof under the conditions named here, and a random search. Gemini (`gemini-helium-high`) reviewed it once: it found lemma 1 right, and four cases that lemma 2 did not name. They are named now. No second look.

**Assumed, not proved here:** a safe start with the ops after it gives the same text, authors and undo as the full history ([study](manual-cut.md), "proof debt"). Everything below is only about who still has which op.

Notation as in the spec, §2. A device D has V_D and the start C_D ⊆ V_D, safe in V_D. It holds the ops V_D ∖ C_D, and of C_D only the facts.

## Lemma 1: two devices that have each other's start can always sync exactly

*Let C_D ⊆ V_g and C_g ⊆ V_D. Let N ⊆ V_g ∖ V_D such that V = V_D ∪ N is closed. Then g still holds all of N. And C_D is safe in V, or C_g is, and in the second case D and g together hold V ∖ C_g.*

1. N ∩ C_g = ∅, since C_g ⊆ V_D. So g holds N.
2. One of C_D and C_g contains the other. Else take x ∈ C_D ∖ C_g and y ∈ C_g ∖ C_D. Now x ∈ V_g ∖ C_g, so y ∈ R(x). In the same way x ∈ R(y). Then x and y are each before the other.
3. If C_D ⊆ C_g: each o ∈ N is outside of C_g, so C_D ⊆ C_g ⊆ R(o), and its reach misses C_g. So C_D is safe in V.
4. If C_g ⊆ C_D: for o ∈ V_g ∖ C_g the start C_g is safe already. For o ∈ V_D ∖ V_g we have o ∉ C_D, so C_g ⊆ C_D ⊆ R(o), and its reach misses C_D. So C_g is safe in V.
5. x ∈ V ∖ C_g: if x ∈ V_g then g holds it. Else x ∈ V_D ∖ V_g, so x ∉ C_D, and D holds it. ∎

Here o is a text op of d. V_D and V_g are closed, R has no cycles, and the reach of an op depends on its own past alone, as in rules v1.

It needs nothing of the past of the two devices. The two inclusions are what they look at when they meet.

## Lemma 2: a device that is waited for never lacks anything that was deleted

*Suppose D deletes C, and every device E with a live grant in V_D has said that it has C. Let E be a member with a first load from the device f(E), which had it from f(f(E)), and so on. Let each first load have been complete, and each device be one store. If D knows no removal of any device in this chain, no statement was false, and neither D nor any of them was put back to an older state, then C ⊆ V_E.*

If V_D has the grant of E, then E's statement says it, and V_E only grows. If not, let f = f(E), at the time t of the load. f took E for a member, so V_f(t) has the grant of E, and V_E ⊇ V_f(t).

- f = D: then V_D(t) ⊆ V_D has the grant, a contradiction.
- V_D has the grant of f: then f has stated at a time s that it has C. Everybody hands on all grants right before any statement. So whoever brought the statement to D brought all grants of V_f(s) first, and the grant of E is not among them. Hence s < t and C ⊆ V_f(s) ⊆ V_f(t) ⊆ V_E.
- V_D does not have the grant of f: the same argument for f, which began earlier. It ends at the latest with the first device, whose grant is in every V. It gives C ⊆ V_f(t′) for the time t′ of f's own first load, so C ⊆ V_f(t) ⊆ V_E. ∎

**Hence:** among devices that stay members, every sync is exact, in every order and over any path. The cases in which a device begins anew (spec, §4) are those that the lemma leaves out.

**Nothing typed is lost** then either: it begins anew only by its own hand, and what does not fit stays on it.

## The search

[`experiments/local-deletion/search.py`](../../../experiments/local-deletion/search.py) plays random histories: two to six devices, edits on the present text and on old versions, undo, sync between any two, whole or broken off, deletions, new devices, removals, new grants, a disk that is put back, and history that is fetched back.

It checks: each exchange is exact as lemma 1 says, no device of lemma 2 begins anew, each start is safe by the definition itself, at the end all members have the same ops, and every edit is merged or set aside somewhere, unless it was lost with a disk.

- **All rules:** 231,208 histories with 80,845 deletions and 2,585 new beginnings, no failure.
- **One rule off,** each fails: `wait` (nobody is asked), `safe` (the start is only closed), `compare` (§4's first look is left out), `grants` (statements travel without the grants, 4 of 198,060).
- **What it found:** a device that was let in by one that is removed at the same moment, or whose disk is then put back. Both are named in the spec now.

**Not covered:** the replay of a text, real undo (its reach is a random set here), waiting ops, several documents, names, the tree, the facts that stay, remote mode, a key that moves, first loads that break off, grants that come in the middle of a session, and members that lie. A device that somebody removed, or whose first load came from such a one, counts as removed for all, also towards one who does not know of it.

## As a Markov chain

Let V_0 ⊆ V_1 ⊆ … be what a device has after each step, with V_{n+1} = V_n ∪ {o_{n+1}}. The text at n is a function of V_n. Let X_n = (C, what stays of C, V_n ∖ C) for a safe C, where "what stays" is the list of the spec's §7: the letters with their IDs and authors, and the facts.

- If C is safe in V_{n+1}, then X_{n+1} = F(X_n, o_{n+1}) with a fixed F, and the text is a function of X_n. What was before C does not enter.
- If not, the giver brings its own start C′ ⊆ C with the ops between. The input is then (o_{n+1}, X′), and X_{n+1} is again a function of X_n and the input.

So the present state is enough for the future, and the past can be forgotten. In a Markov chain X_{n+1} = F(X_n, ξ_{n+1}) the same is true, with independent ξ. Here F is fixed and nothing is random, so this is an analogy: the state is sufficient, and no statement on probabilities is made. In the second case the input carries the piece of the past that it needs, so the state is sufficient only together with such inputs. The analogy ends where a question is *about* the past: an old version, a name, an undo below the start. These are not functions of X_n, and so they are what a deletion costs.
