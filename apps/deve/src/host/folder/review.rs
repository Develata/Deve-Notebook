//! Adapt local review pages to the wire. Only a single display or
//! export can be buffered across calls. The client checks one revision.
use super::Request;
use deve_core::folder::{Connection, Error as Fault, Run};
use deve_model::{BranchId, code::Code, wire::*};
use sha2::{Digest as _, Sha256};

const BLOCK: usize = FOLDER_BYTES;
const INVALID: Fault = Fault::Code(Code::PathBlocked);

pub(super) fn page(offset: u64, len: usize) -> (std::ops::Range<usize>, Option<u64>) {
    let start = usize::try_from(offset).unwrap_or(usize::MAX).min(len);
    let end = start.saturating_add(FOLDER_ROWS).min(len);
    (start..end, (end < len).then_some(end as u64))
}

#[derive(PartialEq)]
enum Item {
    Copy(FolderCopy),
    Mark(FolderMarkId),
    Candidate(BranchId),
}

struct Buffer {
    conn: u64,
    item: Item,
    data: Vec<u8>,
    stamp: [u8; 32],
}

#[derive(Default)]
pub(super) struct Review(Option<Buffer>);

impl Review {
    pub(super) fn reader(&self) -> Option<u64> {
        self.0.as_ref().map(|b| b.conn)
    }

    fn block(
        &mut self,
        conn: u64,
        item: Item,
        offset: u64,
        load: impl FnOnce() -> Result<Vec<u8>, Fault>,
    ) -> Result<FolderBlock, Fault> {
        let buffer = match self.0.take() {
            Some(last) if offset != 0 && last.conn == conn && last.item == item => last,
            _ => {
                let data = load()?;
                let stamp = Sha256::digest(&data).into();
                Buffer {
                    conn,
                    item,
                    data,
                    stamp,
                }
            }
        };
        let start = usize::try_from(offset).map_err(|_| INVALID)?;
        if start > buffer.data.len() {
            return Err(INVALID);
        }
        let mut end = start.saturating_add(BLOCK).min(buffer.data.len());
        if !matches!(buffer.item, Item::Copy(_)) {
            // A displayed block ends before the next complete scalar.
            for _ in 0..3 {
                if !buffer.data.get(end).is_some_and(|b| b & 0xc0 == 0x80) {
                    break;
                }
                end -= 1;
            }
            if std::str::from_utf8(&buffer.data[start..end]).is_err() {
                return Err(INVALID);
            }
        }
        let reply = FolderBlock {
            data: Bytes(buffer.data[start..end].to_vec()),
            stamp: buffer.stamp,
            next: (end < buffer.data.len()).then_some(end as u64),
        };
        if reply.next.is_some() {
            self.0 = Some(buffer);
        }
        Ok(reply)
    }

    pub fn run(
        &mut self,
        conn: u64,
        writer: &mut Connection,
        run: Option<&mut Run<'_>>,
        request: Request,
    ) -> Result<Reply<'static>, Fault> {
        Ok(match request {
            Request::Candidates(req) => {
                let page = writer.candidates(req.offset)?;
                let candidates = page
                    .rows
                    .into_iter()
                    .map(|v| FolderCandidate {
                        branch: v.branch,
                        doc: v.doc,
                        reason: Bytes(format!("{:?}", v.reason).into_bytes()),
                        time: v.time,
                    })
                    .collect();
                Reply::FolderCandidates(FolderCandidatePage {
                    candidates,
                    next: page.next,
                })
            }
            Request::CandidateShow(req) => Reply::FolderCandidateShow(self.block(
                conn,
                Item::Candidate(req.branch),
                req.offset,
                || writer.show_candidate(req.branch).map(String::into_bytes),
            )?),
            Request::Marks(req) => {
                let page = writer.marks(req.offset, req.saved_over)?;
                let marks = page
                    .rows
                    .into_iter()
                    .map(|v| FolderMark {
                        id: FolderMarkId {
                            doc: v.doc,
                            number: v.number,
                            stamp: v.stamp,
                        },
                        start: v.range.start,
                        end: v.range.end,
                        reason: Bytes(format!("{:?}", v.reason).into_bytes()),
                    })
                    .collect();
                Reply::FolderMarks(FolderMarkPage {
                    marks,
                    next: page.next,
                })
            }
            Request::MarkShow(req) => Reply::FolderMarkShow(self.block(
                conn,
                Item::Mark(req.id.clone()),
                req.offset,
                || {
                    writer
                        .show_mark(req.id.doc, req.id.number, req.id.stamp)
                        .map(String::into_bytes)
                },
            )?),
            Request::MarkClear(req) => {
                self.0 = None;
                writer.clear_mark(req.doc, req.number, req.stamp)?;
                Reply::FolderMarkClear(Empty {})
            }
            Request::Kept(req) => {
                let rows = writer.copies()?;
                let (range, mut next) = page(req.offset, rows.len());
                let mut copies: Vec<_> = rows[range]
                    .iter()
                    .map(|&(doc, hash, bytes)| FolderKeptItem {
                        id: FolderCopy {
                            doc: Some(doc),
                            key: Bytes(hash.to_vec()),
                        },
                        bytes,
                    })
                    .collect();
                if next.is_none()
                    && let Some(run) = run
                {
                    let skip = req.offset.saturating_sub(rows.len() as u64);
                    let (items, more) = run.unknown(writer, skip, FOLDER_ROWS - copies.len())?;
                    copies.extend(items.into_iter().map(|item| FolderKeptItem {
                        id: FolderCopy {
                            doc: None,
                            key: Bytes(item.key),
                        },
                        bytes: item.size,
                    }));
                    if more {
                        next = req.offset.checked_add(copies.len() as u64);
                    }
                }
                Reply::FolderKept(FolderKeptPage { copies, next })
            }
            Request::Export(req) => {
                let key = req.copy.key.0.as_slice();
                let block = if let Some(doc) = req.copy.doc {
                    let hash = key.try_into().map_err(|_| INVALID)?;
                    self.block(conn, Item::Copy(req.copy), req.offset, || {
                        writer.export(doc, hash)
                    })?
                } else {
                    let (data, stamp, next) = run
                        .ok_or(INVALID)?
                        .fragment(writer, key, req.offset, BLOCK)?;
                    FolderBlock {
                        data: Bytes(data),
                        stamp,
                        next,
                    }
                };
                Reply::FolderExport(block)
            }
            Request::Discard(copy) => {
                self.0 = None;
                if let Some(doc) = copy.doc {
                    writer.discard(doc, copy.key.0.try_into().map_err(|_| INVALID)?)?;
                } else {
                    run.ok_or(INVALID)?.discard_unknown(writer, &copy.key.0)?;
                }
                Reply::FolderDiscard(Empty {})
            }
            _ => unreachable!("not a review command"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_continuation_has_one_reader_one_item_and_one_revision() {
        let mut view = Review::default();
        let first = || Item::Candidate(BranchId([1; 16]));
        let second = || Item::Candidate(BranchId([2; 16]));
        let value = format!("{}🍑!", "-".repeat(BLOCK - 2));
        let load = || Ok(value.as_bytes().to_vec());
        let a = view.block(1, first(), 0, load).unwrap();
        let n = (BLOCK - 2) as u64;
        assert_eq!(a.next, Some(n));
        assert_eq!(a.data.0, value.as_bytes()[..n as usize]);
        let b = view.block(1, first(), n, || panic!("reloaded")).unwrap();
        assert_eq!(b.next, None);
        assert_eq!(b.data.0, "🍑!".as_bytes());
        assert_eq!(a.stamp, b.stamp);
        let changed = || Ok::<_, Fault>(vec![b'x'; BLOCK]);
        for (reader, item, offset) in [(2, first(), n), (1, second(), n), (1, first(), 0)] {
            view.block(1, first(), 0, load).unwrap();
            let page = view.block(reader, item, offset, changed).unwrap();
            assert_ne!(page.stamp, a.stamp);
            assert_eq!(page.data.0, &changed().unwrap()[offset as usize..]);
        }
        assert!(view.block(1, first(), n + 1, load).is_err());
        assert!(view.block(1, first(), u64::MAX, load).is_err());
    }

    #[test]
    fn pages_include_the_tail_once_and_allow_an_empty_list() {
        assert_eq!(page(0, 0), (0..0, None));
        assert_eq!(page(0, 33), (0..32, Some(32)));
        assert_eq!(page(32, 33), (32..33, None));
        assert_eq!(page(u64::MAX, 33), (33..33, None));
    }
}
