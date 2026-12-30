//! JSON Lines v1. Keep this independent of the host protocol and CLI display.

use crate::hex;
use deve_ledger::State;
use deve_ledger::store::{ExportLine, Reader, Result};
use deve_model::{
    ActorKind, NodeKind, NodeRef, OpId, Payload, ProposalScope, RevocationReason, Target,
};
use serde_json::{Value, json};
use std::io::{BufWriter, Write};

/// Write one committed snapshot, including stored non-admissions. Discard
/// the stream on any error. Do not close the store from the output sink.
pub fn export(reader: &Reader, output: impl Write) -> Result<()> {
    let mut out = BufWriter::new(output);
    reader.visit_export(|line| {
        serde_json::to_writer(&mut out, &object(line))?;
        out.write_all(b"\n")
    })?;
    out.flush()?;
    Ok(())
}

fn ids<'a>(ids: impl Iterator<Item = &'a OpId>) -> Vec<String> {
    ids.map(|id| hex(&id.0)).collect()
}

fn object(line: ExportLine<'_>) -> Value {
    match line {
        ExportLine::Header {
            repo,
            per_dag,
            ordered,
            unadmitted,
        } => json!({
            "format": "deve-export", "version": 1, "repo": hex(&repo.0),
            "per_dag": per_dag.to_string(), "ordered": ordered.to_string(),
            "unadmitted": unadmitted.to_string()
        }),
        ExportLine::Op {
            decoded,
            frame,
            state,
            seq,
            received_ms,
        } => {
            let op = &decoded.op;
            let target = match op.target {
                Target::Repository => "repository".into(),
                Target::Tree => "tree".into(),
                Target::Doc(id) => hex(&id.0),
            };
            let status = match state {
                State::Admitted => "admitted",
                State::Held(_) => "held",
                State::Parked => "parked",
                State::Rejected(_) => "rejected",
            };
            let mut row = json!({
                "id": hex(&decoded.id.0), "rules": op.rules, "repo": hex(&op.repo.0),
                "target": target, "branch": hex(&op.branch.0), "signer": hex(&op.signer.0),
                "signature": hex(&frame[frame.len() - deve_ledger::SIGNATURE_LEN..]),
                "author": hex(&op.author.0), "grant": op.grant.map(|id| hex(&id.0)),
                "intent": hex(&op.intent.0), "parents": ids(op.parents.iter()),
                "auth_deps": ids(op.auth_deps.iter()), "payload": payload(&op.payload),
                "state": status, "reason": state.reason(), "seq": seq.map(|n| n.to_string()),
                "received_ms": received_ms.map(|t| t.to_string())
            });
            // Move the largest string straight into the row.
            row["frame"] = Value::String(hex(frame));
            row
        }
    }
}

fn payload(payload: &Payload) -> Value {
    match payload {
        Payload::Insert { pos, text } => json!({"kind":"insert", "pos":pos, "text":text}),
        Payload::Delete { pos, len } => json!({"kind":"delete", "pos":pos, "len":len}),
        Payload::Move(m) => {
            let child = match m.child {
                NodeRef::Existing(id) => hex(&id.0),
                NodeRef::New(NodeKind::Doc) => "new_doc".into(),
                NodeRef::New(NodeKind::Dir) => "new_dir".into(),
            };
            json!({"kind":"move", "child":child, "new_parent":hex(&m.new_parent.0), "name":m.name})
        }
        Payload::Undo { target } => json!({
            "kind":"undo", "target":{"author":hex(&target.author.0), "intent":hex(&target.intent.0)}
        }),
        Payload::Revert { targets } => json!({"kind":"revert", "targets":ids(targets.iter())}),
        Payload::Anchor(a) => json!({
            "kind":"anchor", "name":a.name, "message":a.message, "frontier":ids(a.frontier.iter())
        }),
        Payload::Grant(g) => {
            let authors = g
                .authors
                .iter()
                .map(|a| {
                    let kind = match a.kind {
                        ActorKind::Person => "person",
                        ActorKind::Agent => "agent",
                        ActorKind::ExternalEditor => "external_editor",
                        ActorKind::Plugin => "plugin",
                        ActorKind::Peer => "peer",
                    };
                    json!({"actor":hex(&a.actor.0), "kind":kind, "label":a.label})
                })
                .collect::<Vec<_>>();
            let proposals = match &g.proposals {
                ProposalScope::None => json!("none"),
                ProposalScope::Any => json!("any"),
                ProposalScope::List(ids) => {
                    json!(ids.iter().map(|id| hex(&id.0)).collect::<Vec<_>>())
                }
            };
            json!({
                "kind":"grant", "grantee":hex(&g.grantee.0), "authors":authors, "main":g.main,
                "proposals":proposals, "caps":g.caps.0, "lease_term":g.lease_term.to_string(),
                "enrolment":g.enrolment.map(|v| hex(&v)), "label":g.label
            })
        }
        Payload::Revocation(r) => {
            let reason = match r.reason {
                RevocationReason::Revoked => "revoked",
                RevocationReason::LeaseExpired => "lease_expired",
            };
            json!({"kind":"revocation", "grant":hex(&r.grant.0), "reason":reason})
        }
    }
}
