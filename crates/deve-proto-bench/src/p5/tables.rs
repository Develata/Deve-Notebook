use super::{
    fixture::{Setup, ins},
    run::{Case, measure},
};
use anyhow::{Result, ensure};
use redb::{ReadableDatabase, ReadableTableMetadata, TableHandle};
use serde_json::{Value, json};

// Public on-disk table names. Use redb stats after the only writer has closed.
// Only primary tables survive a drop of the derived state. Enumerating
// redb handles keeps the bench independent of the reach index layout.
const PRIMARY: &[&str] = &[
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "requests",
    "request_chunks",
    "rejected_seen",
    "aliases",
];

pub(super) fn run(case: Case) -> Result<Value> {
    let n = case.size(1_000_000, 12);
    let mut s = Setup::new(case, false)?;
    s.history(n - 1)?;
    s.flush()?;
    s.store.metrics_trace_writes();
    s.text(ins(n - 1, "x"))?;
    s.flush()?;
    let append = crate::p2d::page_report(&s.dir.0, &s.store.metrics_take_writes())?;
    let samples = s.store.metrics_membership_samples()?;
    let before = s.store.metrics_answer_digest(&samples)?;
    let (work, report) = measure(|| s.store.metrics_rebuild());
    let work = work?;
    let trace = s.store.metrics_take_writes();
    let after = s.store.metrics_answer_digest(&samples)?;
    ensure!(
        before.stable == after.stable
            && before.membership == after.membership
            && after.false_transitive_l_r == [0, 0]
    );
    let writes = crate::p2d::page_report(&s.dir.0, &trace)?;
    s.store.close()?;
    let db = redb::Database::open(s.dir.0.join("ledger.redb"))?;
    let txn = db.begin_read()?;
    let mut stats = json!({});
    let mut bytes = 0;
    for handle in txn.list_tables()? {
        let name = handle.name().to_owned();
        if PRIMARY.contains(&name.as_str()) {
            continue;
        }
        let table = txn.open_untyped_table(handle)?;
        let name = name.as_str();
        let st = table.stats()?;
        bytes += st.stored_bytes() + st.metadata_bytes() + st.fragmented_bytes();
        stats[name] = json!({"rows":table.len()?,"stored_bytes":st.stored_bytes(),"metadata_bytes":st.metadata_bytes(),
            "fragmented_bytes":st.fragmented_bytes(),"last_write_pages":writes["last_writes"][name].as_u64().unwrap_or_default()});
    }
    Ok(
        json!({"history":n,"derived_bytes":bytes,"tables":stats,"rebuild":report.value(),
        "append_writes":append,"writes":writes,"index_puts":work[2],"answers_equal":true,"membership_samples":samples.len()}),
    )
}
