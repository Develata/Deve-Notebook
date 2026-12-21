//! Signed setup in bounded batches, before the engine installs its MAIN view.
use super::run::{Case, Report, measure};
use crate::spike2::ids::{self, Device, Repo, Signed, Writer};
use anyhow::{Result, bail, ensure};
use deve_core::{
    At, CommandAnswer, DeviceSignError, DeviceSigner, Engine, Scope, Session, diff::DiffLimits,
};
use deve_ledger::store::{
    CommandSettlement, Options, Receipt, ReceiptState, Settlement, Store, codec::RequestKey,
};
use deve_model::{
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
    *,
};
use std::{num::NonZeroUsize, path::PathBuf};

pub const MAIN: BranchId = BranchId::MAIN;
pub const CLOCK: deve_ledger::store::Clock<'static> = &|| Some(1000);
impl DeviceSigner for Device {
    fn public_key(&self) -> SignerKey {
        self.key
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(deve_ledger::sign_op(&self.seed, body))
    }
}
pub struct Directory(pub PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("removing fixture {:?}: {e}", self.0);
        }
    }
}
pub struct Setup {
    pub store: Store,
    pub dir: Directory,
    pub repo: Repo,
    pub writer: Writer,
    pub doc: DocId,
    pub tree: OpId,
    pub head: Option<OpId>,
    seq: u64,
    pending: Vec<Vec<u8>>,
    bytes: usize,
}
pub struct Host {
    pub e: Engine,
    _dir: Directory,
    pub repo: Repo,
    pub writer: Writer,
    pub doc: DocId,
    pub session: Session,
    seq: u64,
}
fn grant(repo: &Repo, device: &Device, actor: ActorId, n: usize, parents: Frontier) -> Signed {
    ids::grant_op(
        repo,
        parents,
        Grant {
            grantee: device.key,
            authors: vec![AuthorEntry {
                actor,
                kind: ActorKind::Person,
                label: "editor".into(),
            }],
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(Caps::ALL_V1),
            lease_term: 0,
            enrolment: None,
            label: format!("grant-{n}"),
        },
    )
}

pub fn movement(child: NodeRef, name: &str) -> Payload {
    Payload::Move(TreeMove {
        child,
        new_parent: NodeId::ROOT,
        name: name.into(),
    })
}
pub fn ins(pos: usize, text: &str) -> Payload {
    Payload::Insert {
        pos: pos as u32,
        text: text.into(),
    }
}
pub fn splice(pos: usize, len: usize, text: &str) -> Splice<'_> {
    Splice {
        pos: pos as u32,
        len: len as u32,
        text,
    }
}
pub fn base(head: OpId, n: u64) -> CommandBase {
    CommandBase {
        branch: MAIN,
        base: [head].into(),
        intent: IntentId::from_u64(1_000_000_000 + n),
    }
}
impl Setup {
    pub fn new(case: Case, count: bool) -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "p5-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&path)?;
        let dir = Directory(path);
        let repo = Repo::from_seed(182);
        let device = ids::device(182, "editor");
        let author = ids::actor(182, "editor");
        let g = grant(&repo, &device, author, 0, Frontier::root());
        let writer = Writer {
            device,
            author,
            grant: g.id,
        };
        let d = writer.op(
            &repo,
            Target::Tree,
            IntentId::from_u64(1),
            Frontier::root(),
            [g.id].into(),
            movement(NodeRef::New(NodeKind::Doc), "doc"),
        );
        let mut store = Store::create(
            &dir.0,
            &repo.descriptor,
            repo.id,
            Options {
                replica_budget: case.judge,
                a3_counting: count,
                ..Default::default()
            },
            CLOCK,
        )?;
        store.set_shadow_oracle(false);
        let mut s = Self {
            store,
            dir,
            repo,
            writer,
            doc: NodeId(d.id.0),
            tree: d.id,
            head: None,
            seq: 2,
            pending: vec![],
            bytes: 0,
        };
        s.push(g)?;
        s.flush()?;
        s.push(d)?;
        Ok(s)
    }
    pub fn grants(&mut self, n: usize) -> Result<()> {
        let mut parent = self.writer.grant;
        for i in 1..n {
            parent = self.push(grant(
                &self.repo,
                &self.writer.device,
                self.writer.author,
                i,
                [parent].into(),
            ))?;
        }
        Ok(())
    }
    pub fn push(&mut self, op: Signed) -> Result<OpId> {
        if self.pending.len() >= 2048 || self.bytes + op.frame.len() > 4 << 20 {
            self.flush()?;
        }
        self.bytes += op.frame.len();
        self.pending.push(op.frame);
        Ok(op.id)
    }
    pub fn flush(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let frames: Vec<_> = self.pending.iter().map(Vec::as_slice).collect();
        let digest = RequestV1::signed_entry(self.repo.id, &frames)?.digest();
        let key = RequestKey {
            creating_key: self.writer.device.key,
            request_id: (self.seq as u128).to_be_bytes(),
        };
        self.seq += 1;
        let answer = self
            .store
            .settle_entry(key, self.repo.id, digest, &frames, CLOCK)?;
        ensure!(
            matches!(&answer,Settlement::Receipt(r) if r.state==ReceiptState::Committed && r.op_count==frames.len() as u64),
            "fixture: {answer:?}"
        );
        self.pending.clear();
        self.bytes = 0;
        Ok(())
    }
    pub fn nodes(&mut self, n: usize, same_name: bool) -> Result<()> {
        for i in 1..n {
            let name = if same_name {
                "doc".into()
            } else {
                format!("node-{i}")
            };
            let op = self.writer.op(
                &self.repo,
                Target::Tree,
                IntentId::from_u64(10_000_000 + i as u64),
                [self.tree].into(),
                Frontier::root(),
                movement(NodeRef::New(NodeKind::Doc), &name),
            );
            self.tree = self.push(op)?;
        }
        Ok(())
    }
    pub fn text(&mut self, payload: Payload) -> Result<OpId> {
        self.seq += 1;
        let op = self.writer.text(
            &self.repo,
            self.doc,
            IntentId::from_u64(self.seq),
            self.head.into_iter().collect(),
            payload,
        );
        let id = self.push(op)?;
        self.head = Some(id);
        Ok(id)
    }
    pub fn history(&mut self, n: usize) -> Result<OpId> {
        for pos in 0..n {
            self.text(ins(pos, "x"))?;
        }
        Ok(self.head.unwrap())
    }
    pub fn string(&mut self, s: &str) -> Result<OpId> {
        let mut rest = s;
        let mut pos = 0;
        while !rest.is_empty() {
            let at = rest.floor_char_boundary(rest.len().min(1 << 19));
            let (chunk, tail) = rest.split_at(at);
            self.text(ins(pos, chunk))?;
            pos += chunk.chars().count();
            rest = tail;
        }
        Ok(self.head.unwrap())
    }
    pub fn open(mut self, case: Case, limits: Option<DiffLimits>) -> Result<Host> {
        self.flush()?;
        let signer = Box::new(self.writer.device.clone());
        let clock = Box::new(|| Some(1000u64));
        let e = if let Some(limits) = limits {
            Engine::with_diff_limits(self.store, &self.dir.0, case.view, signer, clock, limits)?
        } else {
            Engine::new(self.store, &self.dir.0, case.view, signer, clock)?
        };
        let session = e.open_session(self.writer.device.key)?;
        Ok(Host {
            e,
            _dir: self.dir,
            repo: self.repo,
            writer: self.writer,
            doc: self.doc,
            session,
            seq: 1_000_000_000,
        })
    }
}
impl Host {
    pub fn read(&mut self, branch: BranchId, at: &At) -> Result<()> {
        self.e.view_get(
            branch,
            at,
            Scope::Document(self.doc),
            None,
            NonZeroUsize::MIN,
        )?;
        Ok(())
    }
    pub fn edit<'a>(&self, head: OpId, merge: bool, input: EditInput<'a>) -> Command<'a> {
        Command::DocEdit {
            doc: self.doc,
            base: base(head, self.seq),
            merge,
            input,
        }
    }
    pub fn command(&mut self, command: Command<'_>) -> Result<(Receipt, Report)> {
        let request = RequestV1::command(self.repo.id, self.writer.author, command)?;
        self.seq += 1;
        let (answer, report) = super::run::command(|| {
            self.e
                .command(&self.session, (self.seq as u128).to_be_bytes(), &request)
        });
        let answer = answer?;
        let CommandAnswer::Settled(CommandSettlement::Settled {
            settlement: Settlement::Receipt(r),
            ..
        }) = answer
        else {
            bail!("command: {answer:?}")
        };
        report.check_command()?;
        ensure!(r.digest == request.digest());
        Ok((r, report))
    }
    pub fn signed(&mut self, frames: &[&[u8]]) -> Result<(Receipt, Report)> {
        self.seq += 1;
        let key = RequestKey {
            creating_key: self.writer.device.key,
            request_id: (self.seq as u128).to_be_bytes(),
        };
        let digest = RequestV1::signed_entry(self.repo.id, frames)?.digest();
        let (result, report) = measure(|| {
            self.e
                .settle_entry(key, self.repo.id, digest, frames, CLOCK)
        });
        let Settlement::Receipt(r) = result? else {
            bail!("missing signed receipt")
        };
        report.check_command()?;
        Ok((r, report))
    }
    pub fn committed(&mut self, command: Command<'_>) -> Result<(OpId, Report)> {
        let (r, report) = self.command(command)?;
        ensure!(
            r.state == ReceiptState::Committed && r.op_count == 1,
            "expected one op: {:?}",
            r.state
        );
        Ok((r.inline_ops[0].id, report))
    }
}
