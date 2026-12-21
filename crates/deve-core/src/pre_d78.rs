//! Snapshot of version membership and replay from 7a45b8a46.
use super::*;

fn contains(cut: &ReadCut<'_>, frontier: &Frontier, id: OpId) -> deve_ledger::store::Result<bool> {
    if frontier.contains(&id) {
        return Ok(true);
    }
    for &head in frontier.iter() {
        if cut.covers_l(head, id)? == Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Stage 9 (WrongParentDag, BranchViolation) keeps each visible op's R
/// parents on the same target and visible on the read branch. R edges are
/// also L edges, so closure_L(F) contains those parents. Thus removing
/// direct parents leaves exactly the R-maximal visible ops. In height order
/// we can instead remove the running heads each op covers, using headers
/// and reachability alone. L paths may cross invisible dependencies.
pub(super) fn replay_heads(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    branch: BranchId,
    target: Target,
) -> deve_ledger::store::Result<Frontier> {
    if target == Target::Repository || frontier.is_empty() {
        return Ok(Frontier::root());
    }
    let mut heads = Vec::new();
    let mut peers = Vec::new();
    let mut level = 0;
    cut.visit_history(target, None, |height, id| {
        if !visible_header(&header(cut, id)?, branch) || !contains(cut, frontier, id)? {
            return Ok(true);
        }
        // Equal-height ops cannot cover one another. Keep them out of the scan.
        if height != level {
            heads.append(&mut peers);
            level = height;
        }
        let mut i = 0;
        while i < heads.len() {
            if cut.covers_r(id, heads[i])? == Some(true) {
                heads.swap_remove(i);
            } else {
                i += 1;
            }
        }
        peers.push(id);
        Ok(true)
    })?;
    Ok(heads.into_iter().chain(peers).collect())
}
