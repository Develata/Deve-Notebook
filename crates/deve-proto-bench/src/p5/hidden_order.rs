use super::{fixture::*, run::Case};
use anyhow::{Result, ensure};
use deve_core::At;
use deve_ledger::store::ReceiptState;
use deve_model::{Frontier, IntentId, Payload, request::EditInput};
use serde_json::{Value, json};

pub(super) fn cases(smoke: bool) -> Vec<String> {
    let histories = if smoke {
        vec![8, 16]
    } else {
        vec![1000, 10000, 100000]
    };
    let slots = if smoke {
        vec![1, 13]
    } else {
        vec![1, 10, 100, 1000, 10000, 100000, 4_000_000]
    };
    histories
        .into_iter()
        .flat_map(|n| {
            slots
                .iter()
                .flat_map(move |slot| ["whole", "tail"].map(|list| format!("{list}-{n}-{slot}")))
        })
        .collect()
}
pub(super) fn run(case: Case) -> Result<Value> {
    // `whole`: the list rebuilds the whole history, so every run has its
    // name. `tail`: it rebuilds from a critical prefix inside B.
    let (list, rest) = case.name.split_once('-').unwrap();
    let whole = list == "whole";
    let (history, slot) = rest.split_once('-').unwrap();
    let (history, slot) = (history.parse::<usize>()?, slot.parse::<usize>()?);
    let mut s = Setup::new(case, false)?;
    // X2 with a long prefix. A linear history keeps a critical prefix
    // inside B (`tail`).
    let prefix = history - 2 - slot.div_ceil(1 << 19) - usize::from(whole);
    s.history(prefix)?;
    let b = s.text(ins(prefix, "abcde"))?;
    s.text(Payload::Delete {
        pos: (prefix + 2) as u32,
        len: 1,
    })?;
    for i in (0..slot).step_by(1 << 19) {
        s.text(ins(prefix + 2 + i, &"X".repeat((slot - i).min(1 << 19))))?;
    }
    if whole {
        // A concurrent root past the test slot leaves no critical prefix
        // inside B but the empty one.
        let root = s.writer.text(
            &s.repo,
            s.doc,
            IntentId::from_u64(8000000),
            Frontier::root(),
            ins(0, "!"),
        );
        s.push(root)?;
    }
    let mut h = s.open(case, None)?;
    h.read(MAIN, &At::Tip)?;
    let mut result = json!({"list":list,"history":history,"slot_chars":slot,"hidden_chars":1});
    for merge in [false, true] {
        let cmd = h.edit(
            b,
            merge,
            EditInput::Splices(vec![splice(prefix + 1, 3, "")]),
        );
        let (r, report) = h.command(cmd)?;
        ensure!(
            if merge {
                r.state == ReceiptState::Committed
            } else {
                matches!(r.state, ReceiptState::Rejected { .. })
            },
            "unexpected {:?}",
            r.state
        );
        // D93: a `--merge` commit never asks for names. A refusal asks
        // when its detail reaches a nameless run: a deleted character older
        // than the prefix the list rebuilds from. In `whole` that prefix is
        // the empty one, so `diff_since` names every run and the refusal
        // never asks for names.
        let counts = report.counts();
        ensure!(
            counts.diff_since == 1 && counts.diff_since_named == u64::from(!merge && !whole),
            "unexpected list counts: {counts:?}"
        );
        result[if merge { "merge" } else { "refusal" }] = report.value();
    }
    Ok(result)
}
