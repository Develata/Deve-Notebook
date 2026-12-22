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
            slots.iter().flat_map(move |slot| {
                ["resident", "rebuild"].map(|mode| format!("{mode}-{n}-{slot}"))
            })
        })
        .collect()
}
pub(super) fn run(case: Case) -> Result<Value> {
    let (walker, rest) = case.name.split_once('-').unwrap();
    let resident = walker == "resident";
    let (history, slot) = rest.split_once('-').unwrap();
    let (history, slot) = (history.parse::<usize>()?, slot.parse::<usize>()?);
    let mut s = Setup::new(case, false)?;
    // X2 with a long prefix. A linear history leaves the walker cleared.
    let prefix = history - 2 - slot.div_ceil(1 << 19) - usize::from(resident);
    s.history(prefix)?;
    let b = s.text(ins(prefix, "abcde"))?;
    s.text(Payload::Delete {
        pos: (prefix + 2) as u32,
        len: 1,
    })?;
    for i in (0..slot).step_by(1 << 19) {
        s.text(ins(prefix + 2 + i, &"X".repeat((slot - i).min(1 << 19))))?;
    }
    if resident {
        // A concurrent root past the test slot forces an empty-prefix
        // walker. Two open heads keep it resident until the next command.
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
    let mut result = json!({"walker":walker,"history":history,"slot_chars":slot,"hidden_chars":1});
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
        // than the prefix the list rebuilds from. In the resident case the
        // concurrent root leaves no critical prefix inside B but the empty
        // one, so `diff_since` itself rebuilds the whole history and names
        // every run, and the refusal never asks for names.
        let counts = report.counts();
        ensure!(
            counts.diff_since == 1 && counts.diff_since_named == u64::from(!merge && !resident),
            "unexpected list counts: {counts:?}"
        );
        result[if merge { "merge" } else { "refusal" }] = report.value();
    }
    Ok(result)
}
