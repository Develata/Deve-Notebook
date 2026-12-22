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
            // An ambiguous path pages inside its error.
            let next = [&reply["result"], &reply["error"]["data"]["detail"]]
                .into_iter()
                .find_map(|page| page["next"].as_str());
            let Some(next) = next else {
                continue;
            };
            let Some(query) = query(&send) else {
                continue;
            };
            assert_eq!(base64_slice(next, BEFORE, 32), query, "{id}");
            seen.push(id);
        }
        assert_eq!(seen.len(), 9, "{seen:?}");
    }

    /// The shapes that no reference token has, against the compact form
    /// written out by hand.
    #[test]
    fn a_query_leaves_out_what_the_document_leaves_out() {
        let b = "0".repeat(32);
        let [one, two] = ["1".repeat(64), "2".repeat(64)];
        let intent = "3".repeat(32);
        let view = |scope: &str| {
            (
                "view.get",
                format!(r#""branch":"{b}","at":"tip","scope":{scope}"#),
                format!(r#""branch":"{b}","scope":{scope}"#),
            )
        };
        let history = |sent: String, kept: String| {
            (
                "history.list",
                format!(r#""branch":"{b}","at":"tip","doc":"{one}"{sent}"#),
                format!(r#""branch":"{b}","doc":"{one}"{kept}"#),
            )
        };
        let both = format!(r#","filter":{{"author":"{two}","intent":"{intent}"}}"#);
        let by_intent = format!(r#","filter":{{"intent":"{intent}"}}"#);
        let anchors = |name: &str| {
            (
                "anchor.list",
                format!(r#""branch":"{b}","at":"tip"{name}"#),
                format!(r#""branch":"{b}"{name}"#),
            )
        };
        let cases = [
            view(r#""tree""#),
            view(r#"{"docs":[]}"#),
            history(r#","filter":{}"#.into(), String::new()),
            history(both.clone(), both),
            history(by_intent.clone(), by_intent),
            anchors(""),
            anchors(r#","name":"""#),
            anchors(r#","name":"a \"b\"\n树""#),
            (
                "identity.grants",
                format!(r#""at":"tip","grantee":"{two}""#),
                format!(r#""grantee":"{two}""#),
            ),
        ];
        for (method, sent, kept) in cases {
            let send =
                format!(r#"{{"jsonrpc":"2.0","id":"c1","method":"{method}","params":{{{sent}}}}}"#);
            let compact = format!(r#"{{"method":"{method}","params":{{{kept}}}}}"#);
            assert_eq!(
                query(&send),
                Some(Sha256::digest(&compact).into()),
                "{compact}"
            );
        }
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
