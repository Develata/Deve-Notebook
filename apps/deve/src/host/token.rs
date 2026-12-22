//! P6 binary tokens. The unkeyed checksum detects damage. Dispatch still
//! checks the binding, fingerprints and whether the next position exists.
use TokenError::{Damaged, WrongKind};
use deve_model::{BranchId, DocId, NodeId, OpId, RepoId, wire::Digest};
use sha2::{Digest as _, Sha256};

const VERSION: u8 = 1;
const LIVE: u8 = 1;
const READ: u8 = 2;
const ALIAS: u8 = 3;
const ORDER: u8 = 1;
const CHECKSUM: usize = 16;
const ENVELOPE: usize = 2 + CHECKSUM;
const READ_HEADER: usize = 32 + 32 + 1;

/// Binary size of a live cursor, including the envelope.
pub const LIVE_CURSOR_BYTES: usize = ENVELOPE + 32 + 16 + 32 + 16 + 1 + 32 + 8 + 32 + 32;
/// Binary size of an alias page token.
pub const ALIAS_PAGE_BYTES: usize = ENVELOPE + 32 + 8 + 4;
/// Largest binary read page token (a 255-byte tree name).
pub const MAX_READ_PAGE_BYTES: usize = ENVELOPE + READ_HEADER + 1 + u8::MAX as usize + 32;

/// Both errors map to the wire's Token rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    /// Invalid envelope or field structure.
    #[error("damaged token")]
    Damaged,
    /// A different known token kind.
    #[error("wrong token kind")]
    WrongKind,
}

fn checksum(body: &[u8]) -> Digest {
    Sha256::new()
        .chain_update(b"deve-notebook.token\0")
        .chain_update(body)
        .finalize()
        .into()
}

fn seal(kind: u8, fields: &[&[u8]], position: &[&[u8]]) -> Vec<u8> {
    let parts = fields.iter().chain(position);
    let mut out = Vec::with_capacity(ENVELOPE + parts.clone().map(|p| p.len()).sum::<usize>());
    out.extend([VERSION, kind]);
    for part in parts {
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&checksum(&out)[..CHECKSUM]);
    out
}

fn open(bytes: &[u8], expected: u8) -> Result<&[u8], TokenError> {
    let [VERSION, kind, ..] = bytes else {
        return Err(Damaged);
    };
    let len = bytes.len();
    let valid_len = match *kind {
        LIVE => len == LIVE_CURSOR_BYTES,
        READ => (ENVELOPE + READ_HEADER + 33..=MAX_READ_PAGE_BYTES).contains(&len),
        ALIAS => len == ALIAS_PAGE_BYTES,
        _ => false,
    };
    if !valid_len {
        return Err(Damaged);
    }
    let (body, check) = bytes.split_at(len - CHECKSUM);
    if checksum(body)[..CHECKSUM] != *check {
        return Err(Damaged);
    }
    if *kind != expected {
        return Err(WrongKind);
    }
    Ok(&body[2..])
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], TokenError> {
    let (head, rest) = bytes.split_first_chunk().ok_or(Damaged)?;
    *bytes = rest;
    Ok(*head)
}

/// A live cursor bound to a tree or a single document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveCursor {
    /// SHA-256 of the raw instance bytes.
    pub instance_hash: Digest,
    /// Delivery generation.
    pub generation: [u8; 16],
    /// Repository.
    pub repo: RepoId,
    /// Branch.
    pub branch: BranchId,
    /// None denotes the tree, including its required zero padding.
    pub doc: Option<DocId>,
    /// Last installed commit.
    pub n: u64,
    /// Delivery prefix fingerprint.
    pub prefix: Digest,
    /// Installed version fingerprint.
    pub version: Digest,
}

impl LiveCursor {
    /// Encode a binary live cursor.
    pub fn encode(&self) -> Vec<u8> {
        seal(
            LIVE,
            &[
                &self.instance_hash,
                &self.generation,
                &self.repo.0,
                &self.branch.0,
                &[u8::from(self.doc.is_some())],
                &self.doc.unwrap_or(NodeId::ROOT).0,
                &self.n.to_be_bytes(),
                &self.prefix,
                &self.version,
            ],
            &[],
        )
    }

    /// Check structure only. The store must verify both fingerprints.
    pub fn decode(bytes: &[u8]) -> Result<Self, TokenError> {
        let mut b = open(bytes, LIVE)?;
        Ok(Self {
            instance_hash: take(&mut b)?,
            generation: take(&mut b)?,
            repo: RepoId(take(&mut b)?),
            branch: BranchId(take(&mut b)?),
            doc: match (take(&mut b)?, NodeId(take(&mut b)?)) {
                ([0], NodeId::ROOT) => None,
                ([1], id) => Some(id),
                _ => return Err(Damaged),
            },
            n: u64::from_be_bytes(take(&mut b)?),
            prefix: take(&mut b)?,
            version: take(&mut b)?,
        })
    }
}

/// Position layout supplied by the method. There is no method tag in a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageShape {
    /// tree.list
    TreeList,
    /// tree.resolve
    TreeResolve,
    /// view.get and view.checkout
    View,
    /// anchor.list
    Anchor,
    /// history.list and identity.grants
    History,
}

/// The next item to send. Offsets count elements or Unicode scalars.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PagePosition {
    /// Name (1..=255 UTF-8 bytes), then node ID.
    TreeList(String, NodeId),
    /// Component number, then candidate ID.
    TreeResolve(u32, NodeId),
    /// Tree phase of a view.
    ViewTree(NodeId),
    /// Document phase of a view, with scalar offset.
    ViewDoc(DocId, u32),
    /// Height, then anchor op.
    Anchor(u64, OpId),
    /// Height, op, field (0..=3), then offset in that field.
    History(u64, OpId, u8, u32),
}

/// A read continuation. Compare query and version separately before use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadPage {
    /// Supplied by the call's canonical encoder.
    pub query: Digest,
    /// Fingerprint of the version named by the continuation.
    pub version: Digest,
    /// Next position in order 1.
    pub position: PagePosition,
}

impl ReadPage {
    /// Compare both independently supplied fingerprints. Dispatch must
    /// still judge the position against the actual listing.
    pub fn matches(&self, query: &Digest, version: &Digest) -> bool {
        self.query == *query && self.version == *version
    }

    /// Refuse names and field tags that cannot occur in this layout.
    pub fn encode(&self) -> Result<Vec<u8>, TokenError> {
        use PagePosition::*;
        let position: &[&[u8]] = match &self.position {
            TreeList(name, id) if !name.is_empty() => &[
                &[u8::try_from(name.len()).map_err(|_| Damaged)?],
                name.as_bytes(),
                &id.0,
            ],
            TreeResolve(component, id) => &[&component.to_be_bytes(), &id.0],
            ViewTree(id) => &[&[0], &id.0],
            ViewDoc(doc, offset) => &[&[1], &doc.0, &offset.to_be_bytes()],
            Anchor(h, op) => &[&h.to_be_bytes(), &op.0],
            History(h, op, field @ 0..=3, offset) => {
                &[&h.to_be_bytes(), &op.0, &[*field], &offset.to_be_bytes()]
            }
            _ => return Err(Damaged),
        };
        Ok(seal(
            READ,
            &[&self.query, &self.version, &[ORDER]],
            position,
        ))
    }

    /// Different methods can have identical position bytes. Decoding with
    /// the caller's shape never proves a query match.
    pub fn decode(bytes: &[u8], shape: PageShape) -> Result<Self, TokenError> {
        let (query, version, position) = Self::split(bytes, shape)?;
        Ok(Self {
            query,
            version,
            position: position?,
        })
    }

    /// The envelope and the two fingerprints, with the position left as it
    /// parsed. The checksum has no key, so a position can be malformed in a
    /// token that passes it. The wire document judges the heads before the
    /// position, so a caller needs the fingerprints before it knows whether
    /// the position is usable.
    #[allow(clippy::type_complexity)]
    pub fn split(
        bytes: &[u8],
        shape: PageShape,
    ) -> Result<(Digest, Digest, Result<PagePosition, TokenError>), TokenError> {
        let mut b = open(bytes, READ)?;
        let query = take(&mut b)?;
        let version = take(&mut b)?;
        if take(&mut b)? != [ORDER] {
            return Err(Damaged);
        }
        Ok((query, version, position(b, shape)))
    }
}

fn position(mut b: &[u8], shape: PageShape) -> Result<PagePosition, TokenError> {
    use PagePosition::*;
    let b = &mut b;
    let position = match shape {
        PageShape::TreeList => {
            let [n] = take(b)?;
            if n == 0 || b.len() != usize::from(n) + 32 {
                return Err(Damaged);
            }
            let name = str::from_utf8(b.split_off(..usize::from(n)).ok_or(Damaged)?)
                .map_err(|_| Damaged)?;
            TreeList(name.to_owned(), NodeId(take(b)?))
        }
        PageShape::TreeResolve => TreeResolve(u32::from_be_bytes(take(b)?), NodeId(take(b)?)),
        PageShape::View => match take(b)? {
            [0] => ViewTree(NodeId(take(b)?)),
            [1] => ViewDoc(NodeId(take(b)?), u32::from_be_bytes(take(b)?)),
            _ => return Err(Damaged),
        },
        PageShape::Anchor => Anchor(u64::from_be_bytes(take(b)?), OpId(take(b)?)),
        PageShape::History => {
            let h = u64::from_be_bytes(take(b)?);
            let op = OpId(take(b)?);
            let [field @ 0..=3] = take(b)? else {
                return Err(Damaged);
            };
            History(h, op, field, u32::from_be_bytes(take(b)?))
        }
    };
    if !b.is_empty() {
        return Err(Damaged);
    }
    Ok(position)
}

/// A continuation within a fingerprinted alias table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AliasPage {
    /// Fingerprint of the whole table.
    pub table: Digest,
    /// Next row.
    pub row: u64,
    /// Scalar offset in its name.
    pub offset: u32,
}

impl AliasPage {
    /// Encode a binary alias page.
    pub fn encode(&self) -> Vec<u8> {
        seal(
            ALIAS,
            &[&self.table],
            &[&self.row.to_be_bytes(), &self.offset.to_be_bytes()],
        )
    }

    /// Check structure only. Dispatch checks the table, row and offset.
    pub fn decode(bytes: &[u8]) -> Result<Self, TokenError> {
        let mut b = open(bytes, ALIAS)?;
        Ok(Self {
            table: take(&mut b)?,
            row: u64::from_be_bytes(take(&mut b)?),
            offset: u32::from_be_bytes(take(&mut b)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PagePosition::*;

    const NODE: NodeId = NodeId([7; 32]);
    const OP: OpId = OpId([8; 32]);
    const H: u64 = 0x0102030405060708;
    const OFFSET: u32 = 0x090a0b0c;
    const ALIAS_PAGE: AliasPage = AliasPage {
        table: [9; 32],
        row: H,
        offset: OFFSET,
    };

    fn live(doc: Option<DocId>) -> LiveCursor {
        LiveCursor {
            instance_hash: [1; 32],
            generation: [2; 16],
            repo: RepoId([3; 32]),
            branch: BranchId([4; 16]),
            doc,
            n: H,
            prefix: [5; 32],
            version: [6; 32],
        }
    }

    fn read(position: PagePosition) -> ReadPage {
        ReadPage {
            query: [10; 32],
            version: [11; 32],
            position,
        }
    }

    // Give malformed fields a correct checksum so the decoder reaches them.
    fn checked(mut body: Vec<u8>) -> Vec<u8> {
        let hash = Sha256::new()
            .chain_update(b"deve-notebook.token\0")
            .chain_update(&body)
            .finalize();
        body.extend_from_slice(&hash[..16]);
        body
    }

    #[test]
    fn exact_alias_vector_and_wrong_kinds() {
        let alias = ALIAS_PAGE.encode();
        let mut expected = vec![1, 3];
        expected.extend([9; 32]);
        expected.extend(1..=12);
        // First 16 bytes of an independently computed, tagged SHA-256.
        expected.extend(0x845cb4acdd4ccac3ada48f963dbf7e36_u128.to_be_bytes());
        assert_eq!(alias, expected);
        assert_eq!(alias.len(), 62);
        assert_eq!(AliasPage::decode(&alias), Ok(ALIAS_PAGE));
        assert_eq!(
            ReadPage::decode(&alias, PageShape::TreeList),
            Err(WrongKind)
        );
        assert_eq!(LiveCursor::decode(&alias), Err(WrongKind));
        assert_eq!(AliasPage::decode(&live(None).encode()), Err(WrongKind));
        assert_eq!(
            AliasPage::decode(&read(ViewTree(NODE)).encode().unwrap()),
            Err(WrongKind)
        );
    }

    #[test]
    fn live_scope_is_distinct_even_for_zero_document_id() {
        for doc in [None, Some(NODE), Some(NodeId::ROOT)] {
            let cursor = live(doc);
            let mut body = vec![1, 1];
            body.extend([1; 32]);
            body.extend([2; 16]);
            body.extend([3; 32]);
            body.extend([4; 16]);
            body.push(u8::from(doc.is_some()));
            body.extend(doc.map_or([0; 32], |d| d.0));
            body.extend(1..=8);
            body.extend([5; 32]);
            body.extend([6; 32]);
            let bytes = cursor.encode();
            assert_eq!(bytes, checked(body));
            assert_eq!(bytes.len(), 219);
            assert_eq!(LiveCursor::decode(&bytes), Ok(cursor));
        }
        for i in [98, 99, 130] {
            let mut body = live(None).encode()[..203].to_vec();
            body[i] = 2;
            assert_eq!(LiveCursor::decode(&checked(body)), Err(Damaged));
        }
    }

    fn page_body(pos: &[u8]) -> Vec<u8> {
        let mut body = vec![1, 2];
        body.extend([10; 32]);
        body.extend([11; 32]);
        body.push(1);
        body.extend_from_slice(pos);
        body
    }

    #[test]
    fn exact_positions_and_round_trips() {
        let height = [1, 2, 3, 4, 5, 6, 7, 8].as_slice();
        let offset = [9, 10, 11, 12].as_slice();
        for (shape, position, pos) in [
            (
                PageShape::TreeList,
                TreeList("树".into(), NODE),
                [&[3][..], "树".as_bytes(), &NODE.0].concat(),
            ),
            (
                PageShape::TreeResolve,
                TreeResolve(OFFSET, NODE),
                [offset, &NODE.0].concat(),
            ),
            (
                PageShape::View,
                ViewTree(NODE),
                [&[0][..], &NODE.0].concat(),
            ),
            (
                PageShape::View,
                ViewDoc(NODE, OFFSET),
                [&[1][..], &NODE.0, offset].concat(),
            ),
            (PageShape::Anchor, Anchor(H, OP), [height, &OP.0].concat()),
            (
                PageShape::History,
                History(H, OP, 3, OFFSET),
                [height, &OP.0, &[3], offset].concat(),
            ),
        ] {
            let page = read(position);
            let bytes = page.encode().unwrap();
            assert_eq!(bytes, checked(page_body(&pos)));
            let decoded = ReadPage::decode(&bytes, shape).unwrap();
            assert_eq!(decoded, page);
            assert_eq!(decoded.encode().unwrap(), bytes);
            let mut extra = page_body(&pos);
            extra.push(0);
            assert_eq!(ReadPage::decode(&checked(extra), shape), Err(Damaged));
            for end in 0..pos.len() {
                assert_eq!(
                    ReadPage::decode(&checked(page_body(&pos[..end])), shape),
                    Err(Damaged)
                );
            }
        }
    }

    #[test]
    fn reject_damage_even_with_a_valid_checksum() {
        let bytes = ALIAS_PAGE.encode();
        for end in 0..bytes.len() {
            assert_eq!(AliasPage::decode(&bytes[..end]), Err(Damaged));
        }
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[i] ^= 1;
            assert_eq!(AliasPage::decode(&bad), Err(Damaged));
        }
        for (version, kind) in [(0, 3), (2, 3), (1, 0), (1, 4), (1, 1), (1, 2)] {
            let mut body = bytes[..46].to_vec();
            body[..2].copy_from_slice(&[version, kind]);
            assert_eq!(AliasPage::decode(&checked(body)), Err(Damaged));
        }
        for len in [45, 47] {
            assert_eq!(
                AliasPage::decode(&checked(bytes[..len].to_vec())),
                Err(Damaged)
            );
        }
        for len in [202, 204] {
            assert_eq!(
                LiveCursor::decode(&checked(live(None).encode()[..len].to_vec())),
                Err(Damaged)
            );
        }
        for i in [66, 67] {
            let mut body = page_body(&[0; 33]);
            body[i] = 2;
            assert_eq!(
                ReadPage::decode(&checked(body), PageShape::View),
                Err(Damaged)
            );
        }
        let mut history = [0; 45];
        history[40] = 4;
        assert_eq!(
            ReadPage::decode(&checked(page_body(&history)), PageShape::History),
            Err(Damaged)
        );
        assert_eq!(read(History(H, OP, 4, 0)).encode(), Err(Damaged));
    }

    const SHAPES: [PageShape; 5] = [
        PageShape::TreeList,
        PageShape::TreeResolve,
        PageShape::View,
        PageShape::Anchor,
        PageShape::History,
    ];

    #[test]
    fn every_prefix_and_flip_is_damaged_under_every_decoder() {
        let tokens = [
            live(None).encode(),
            ALIAS_PAGE.encode(),
            read(TreeList("a".into(), NODE)).encode().unwrap(),
            read(History(H, OP, 2, 1)).encode().unwrap(),
        ];
        for bytes in &tokens {
            let all = |t: &[u8]| {
                let mut found = vec![LiveCursor::decode(t).err(), AliasPage::decode(t).err()];
                found.extend(SHAPES.map(|shape| ReadPage::decode(t, shape).err()));
                found
            };
            // No decoder panics on a short input, and a short input is never
            // taken for another kind: the length gate and the checksum come
            // before the kind.
            for end in 0..bytes.len() {
                assert!(all(&bytes[..end]).iter().all(|e| *e == Some(Damaged)));
            }
            // One flipped bit is damage for the token's own decoder and for
            // every other one: the checksum is judged before the kind.
            for i in 0..bytes.len() {
                let mut bad = bytes.clone();
                bad[i] ^= 1;
                assert!(all(&bad).iter().all(|e| *e == Some(Damaged)), "byte {i}");
            }
        }
    }

    #[test]
    fn byte_length_and_utf8_for_names() {
        for name in ["a".to_owned(), "树".repeat(85)] {
            let page = read(TreeList(name.clone(), NODE));
            let bytes = page.encode().unwrap();
            assert_eq!(bytes.len(), 116 + name.len());
            assert_eq!(ReadPage::decode(&bytes, PageShape::TreeList), Ok(page));
        }
        assert_eq!(MAX_READ_PAGE_BYTES, 371);
        for name in [String::new(), "é".repeat(128)] {
            assert_eq!(read(TreeList(name, NODE)).encode(), Err(Damaged));
        }
        for prefix in [&[0][..], &[2, b'a'], &[1, 0xff], &[1, 0xc2, 0xa2]] {
            let pos = [prefix, &NODE.0].concat();
            assert_eq!(
                ReadPage::decode(&checked(page_body(&pos)), PageShape::TreeList),
                Err(Damaged)
            );
        }
    }

    #[test]
    fn shape_does_not_authenticate_query_or_position() {
        let bytes = read(TreeList("abc".into(), NODE)).encode().unwrap();
        assert_eq!(
            ReadPage::decode(&bytes, PageShape::TreeResolve),
            Ok(read(TreeResolve(0x03616263, NODE)))
        );
        assert_eq!(ReadPage::decode(&bytes, PageShape::Anchor), Err(Damaged));
        let decoded = ReadPage::decode(&bytes, PageShape::TreeList).unwrap();
        assert!(decoded.matches(&[10; 32], &[11; 32]));
        for i in [2, 34] {
            let mut changed = bytes[..bytes.len() - 16].to_vec();
            changed[i] ^= 1;
            let other = ReadPage::decode(&checked(changed), PageShape::TreeList).unwrap();
            assert!(!other.matches(&decoded.query, &decoded.version));
        }
    }
}
