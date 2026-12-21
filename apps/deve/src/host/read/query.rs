//! The query a read-page token binds (wire document, "Tokens"): the SHA-256 of
//! the compact form of `{"method":…,"params":…}`, with `at`, `page` and an
//! empty `filter` left out. Members keep the wire document's order, so two
//! hosts of one protocol agree.

use super::Call;
use deve_model::{json::Encode, wire::Digest};
use sha2::{Digest as _, Sha256};

/// `None` for a call whose pages are not of one version's listing.
pub(super) fn of(call: &Call) -> Option<Digest> {
    let query = match call {
        Call::TreeList(c) => Query::new("tree.list")
            .param("branch", &c.branch)
            .param("parent", &c.parent),
        Call::TreeResolve(c) => Query::new("tree.resolve")
            .param("branch", &c.branch)
            .param("root", &c.root)
            .param("components", &c.components),
        Call::ViewGet(c) => Query::new("view.get")
            .param("branch", &c.branch)
            .param("scope", &c.scope),
        Call::ViewCheckout(c) => Query::new("view.checkout")
            .param("branch", &c.branch)
            .param("scope", &c.scope),
        Call::HistoryList(c) => {
            // A filter that names nothing asks for the same rows as none.
            let filter = c
                .filter
                .as_ref()
                .filter(|f| f.author.is_some() || f.intent.is_some());
            let query = Query::new("history.list")
                .param("branch", &c.branch)
                .param("doc", &c.doc);
            match filter {
                None => query,
                Some(filter) => query.param("filter", filter),
            }
        }
        Call::AnchorList { branch, name, .. } => Query::new("anchor.list")
            .param("branch", branch)
            .param("name", &name.as_deref()),
        Call::IdentityGrants(c) => Query::new("identity.grants").param("grantee", &c.grantee),
        _ => return None,
    };
    Some(query.finish())
}

/// The compact JSON goes into the hash as it is written: a path's components
/// can take most of a message.
struct Query {
    hash: Sha256,
    first: bool,
}

impl Query {
    fn new(method: &str) -> Self {
        let mut query = Self {
            hash: Sha256::new(),
            first: true,
        };
        query.hash.update(b"{\"method\":");
        query.write(method);
        query.hash.update(b",\"params\":{");
        query
    }

    /// A member of `params`, left out when the message would leave it out.
    fn param(mut self, name: &str, value: &(impl Encode + ?Sized)) -> Self {
        if value.absent() {
            return self;
        }
        if !std::mem::replace(&mut self.first, false) {
            self.hash.update(b",");
        }
        self.write(name);
        self.hash.update(b":");
        self.write(value);
        self
    }

    fn write(&mut self, value: &(impl Encode + ?Sized)) {
        value
            .write_json(&mut self.hash)
            .expect("a hash takes every byte");
    }

    fn finish(mut self) -> Digest {
        self.hash.update(b"}}");
        self.hash.finalize().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{
        json::{self, Options, Scratch},
        testkit::{Example, examples},
    };

    /// The version and kind bytes before a read page's `query`.
    const BEFORE: usize = 2;

    fn query(send: &str) -> Option<Digest> {
        let mut scratch = Scratch::default();
        let call = json::parse_call(send)
            .unwrap()
            .unwrap()
            .method(true)
            .unwrap()
            .decode(Options::default(), &mut scratch)
            .unwrap();
        of(&Call::owned(call).expect("a read"))
    }

    /// The reference model computed these tokens on its own, from the wire
    /// document.
    #[test]
    fn every_reference_page_token_binds_the_query_the_document_names() {
        let mut seen = Vec::new();
        for Example {
            id, send, reply, ..
        } in examples().examples
        {
            let (Some(send), Some(reply)) = (send, reply) else {
                continue;
            };
            let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
            let Some(next) = reply["result"]["next"].as_str() else {
                continue;
            };
            let Some(query) = query(&send) else {
                continue;
            };
            assert_eq!(base64_slice(next, BEFORE, 32), query, "{id}");
            seen.push(id);
        }
        assert_eq!(seen.len(), 8, "{seen:?}");
    }

    /// `len` bytes from byte `from` of canonical base64.
    fn base64_slice(text: &str, from: usize, len: usize) -> Vec<u8> {
        let mut bits = 0u32;
        let mut held = 0;
        let mut out = Vec::new();
        for c in text.bytes().take_while(|&c| c != b'=') {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => panic!("base64"),
            };
            bits = (bits << 6) | u32::from(value);
            held += 6;
            if held >= 8 {
                held -= 8;
                out.push((bits >> held) as u8);
                bits &= (1 << held) - 1;
            }
        }
        out[from..from + len].to_vec()
    }
}
