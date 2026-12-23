//! What runs beside the typing, as in spike 2's load: cold documents are opened
//! and closed, and traces are imported as signed entries. Both go over the
//! agents' connections, which watch nothing, between their commands.

use super::client::{self, Connection, Job, Run, ns};
use crate::spike2::{
    corpus::ImportSection, frames::ChunkReader, production::plan::request_id, rng::Rng,
    shared::Shared,
};
use anyhow::{Context, Result, bail, ensure};
use deve_model::{DocId, request::RequestV1, wire::*};
use deve_protocol::client::Response;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, mpsc as std_mpsc},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// The most one entry of an import carries. An entry is one transaction on the
/// host's engine thread, so this bounds how long a command waits behind an
/// import: spike 2 bounded a bulk slice at 256 frames, 64 KiB and 4 ms, and its
/// slices held about 58 frames.
pub(super) const ENTRY_FRAMES: usize = 64;
/// And the most bytes of frames, unless one frame alone has more.
pub(super) const ENTRY_BYTES: usize = 64 << 10;

/// How long the importer waits for one entry's answer.
const ANSWER: Duration = Duration::from_secs(300);

/// A cold document to open and close.
pub(super) struct ColdOpen {
    scheduled: Instant,
    doc: DocId,
}

/// One entry of an import.
pub(super) struct Entry {
    import: u16,
    number: u32,
    frames: Vec<Vec<u8>>,
    /// The ops admitted, or nothing if the entry did not commit whole.
    answered: std_mpsc::Sender<Option<u64>>,
}

/// One cold open: from its time, and from when it was sent, to the snapshot
/// installed.
pub(super) struct Opened {
    pub scheduled: Instant,
    pub from_scheduled_ns: u64,
    pub from_sent_ns: u64,
}

/// One import as it ran.
pub(super) struct Imported {
    pub name: String,
    pub frames: u64,
    pub admitted: u64,
    pub entries: u32,
    pub bytes: u64,
    pub scheduled: Instant,
    pub start: Instant,
    /// When the last entry was answered; none if the import did not finish.
    pub completed: Option<Instant>,
    pub longest_entry_ns: u64,
}

/// Hands a cold open to the next agent every `interval`, from the run's start
/// to its end, the documents drawn as spike 2's reader draws them. Returns how
/// many it handed over.
pub(super) fn cold_reader(
    sh: &Shared,
    agents: &[mpsc::UnboundedSender<Job>],
    cold: &[DocId],
    interval: Duration,
    seed: u64,
) -> u64 {
    let mut rng = Rng::derive(seed, "run-reader");
    let mut handed = 0;
    for k in 0u32.. {
        let scheduled = sh.clock.t0 + interval * k;
        if scheduled >= sh.clock.end || !sh.sleep_until(scheduled) {
            break;
        }
        let doc = cold[rng.index(cold.len())];
        let job = Job::Cold(ColdOpen { scheduled, doc });
        if agents[k as usize % agents.len()].send(job).is_err() {
            break;
        }
        handed += 1;
    }
    handed
}

/// Imports each section at its time after the warmup, or when the one before is
/// done if that is later: one entry in flight, the next sent when this one has
/// committed, as each frame names the ones before it.
pub(super) fn importer(
    sh: Arc<Shared>,
    carrier: mpsc::UnboundedSender<Job>,
    file: &Path,
    sections: &[ImportSection],
    at: &[Duration],
) -> Result<Vec<Imported>> {
    let mut imports = Vec::new();
    for (k, (section, offset)) in sections.iter().zip(at).enumerate() {
        let scheduled = sh.clock.warm_end + *offset;
        if !sh.sleep_until(scheduled) {
            break;
        }
        let mut import = Imported {
            name: section.name.clone(),
            frames: section.frames,
            admitted: 0,
            entries: 0,
            bytes: 0,
            scheduled,
            start: Instant::now(),
            completed: None,
            longest_entry_ns: 0,
        };
        let mut reader = ChunkReader::open(file, section.offset, section.len, ENTRY_FRAMES)?;
        let mut whole = true;
        while whole && let Some(chunk) = reader.next_chunk()? {
            for frames in split(chunk) {
                let bytes: usize = frames.iter().map(Vec::len).sum();
                let (answered, answer) = std_mpsc::channel();
                let sent = Instant::now();
                let entry = Entry {
                    import: u16::try_from(k)?,
                    number: import.entries,
                    frames,
                    answered,
                };
                carrier
                    .send(Job::Entry(entry))
                    .ok()
                    .context("the import's connection ended")?;
                let Some(admitted) = await_answer(&sh, &answer)? else {
                    whole = false;
                    break;
                };
                import.longest_entry_ns = import.longest_entry_ns.max(ns(Instant::now(), sent));
                import.admitted += admitted;
                import.entries += 1;
                import.bytes += bytes as u64;
            }
        }
        import.completed = whole.then(Instant::now);
        imports.push(import);
        // What follows would name ops the host does not have.
        if !whole {
            break;
        }
    }
    Ok(imports)
}

/// `chunk` in entries of at most [`ENTRY_BYTES`].
fn split(chunk: Vec<Vec<u8>>) -> Vec<Vec<Vec<u8>>> {
    let mut entries = Vec::new();
    let mut entry: Vec<Vec<u8>> = Vec::new();
    let mut bytes = 0;
    for frame in chunk {
        if !entry.is_empty() && bytes + frame.len() > ENTRY_BYTES {
            entries.push(std::mem::take(&mut entry));
            bytes = 0;
        }
        bytes += frame.len();
        entry.push(frame);
    }
    if !entry.is_empty() {
        entries.push(entry);
    }
    entries
}

fn await_answer(sh: &Shared, answer: &std_mpsc::Receiver<Option<u64>>) -> Result<Option<u64>> {
    let end = Instant::now() + ANSWER;
    loop {
        match answer.recv_timeout(Duration::from_millis(200)) {
            Ok(admitted) => return Ok(admitted),
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                ensure!(!sh.is_failed(), "the run was stopped");
                ensure!(Instant::now() < end, "an entry was not answered");
            }
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                bail!("an entry was dropped unanswered")
            }
        }
    }
}

impl Connection {
    /// Opens a cold document, installs its snapshot and closes it.
    pub(super) async fn cold_open(&mut self, open: ColdOpen) -> Result<()> {
        let sent = Instant::now();
        let window = self.host.limits.window_min_bytes;
        // Its own map: this connection watches nothing else.
        let mut fresh = HashMap::new();
        let subscription = client::open(
            &mut self.host.client,
            &mut fresh,
            usize::MAX,
            open.doc,
            window,
        )
        .await?;
        let installed = Instant::now();
        let close = Call::StreamClose(StreamClose { subscription });
        if let Response::Error(e) = self.host.client.call(&close).await? {
            bail!("stream.close: {e:?}");
        }
        self.tally.cold.push(Opened {
            scheduled: open.scheduled,
            from_scheduled_ns: ns(installed, open.scheduled),
            from_sent_ns: ns(installed, sent),
        });
        Ok(())
    }

    /// Submits one entry of an import. Anything but a commit of every frame as
    /// a new op is a finding.
    pub(super) async fn submit(&mut self, run: &Run, entry: Entry) -> Result<()> {
        let frames: Vec<&[u8]> = entry.frames.iter().map(Vec::as_slice).collect();
        let digest = RequestV1::signed_entry(run.repo, &frames)?.digest();
        let call = Call::EntrySubmit(EntrySubmit {
            repo: run.repo,
            creating_key: self.host.host_key,
            // No client has an index this high.
            request_id: request_id(run.seed, u16::MAX - entry.import, entry.number),
            digest,
            frames: Frames::new(frames.iter().copied())?,
        });
        let count = frames.len() as u64;
        let refused = match self.host.client.call(&call).await? {
            Response::Result(Reply::EntrySubmit(answer)) => match answer.outcome {
                WriteOutcome::Receipt(r) => {
                    ensure!(r.digest == digest, "a receipt of another request");
                    match r.state {
                        ReceiptState::Committed
                            if r.op_count == count && r.ops.iter().all(|o| o.new) =>
                        {
                            None
                        }
                        ReceiptState::Committed => Some(format!(
                            "committed {} ops of {count} frames, or one it had",
                            r.op_count
                        )),
                        ReceiptState::Rejected(rejection) => {
                            Some(rejection.code.name().to_string())
                        }
                    }
                }
                WriteOutcome::Waiting(w) => Some(format!("waiting for {}", w.count)),
            },
            Response::Result(other) => bail!("an entry answered {other:?}"),
            Response::Error(e) => Some(format!("{:?}", e.code())),
        };
        let admitted = refused.is_none().then_some(count);
        if let Some(why) = refused {
            self.tally.findings.push(format!(
                "import {} entry {}: {why}",
                entry.import, entry.number
            ));
        }
        // Gone only if the importer gave up, which fails the run by itself.
        let _ = entry.answered.send(admitted);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ENTRY_BYTES, split};

    #[test]
    fn an_entry_keeps_to_its_bytes_unless_one_frame_is_more() {
        let lengths = |chunk: &[usize]| {
            split(chunk.iter().map(|&n| vec![0; n]).collect())
                .iter()
                .map(|entry| entry.iter().map(Vec::len).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        let half = ENTRY_BYTES / 2;
        assert_eq!(lengths(&[half, half, 1]), [vec![half, half], vec![1]]);
        assert_eq!(
            lengths(&[1, ENTRY_BYTES + 1, 1]),
            [vec![1], vec![ENTRY_BYTES + 1], vec![1]]
        );
    }
}
