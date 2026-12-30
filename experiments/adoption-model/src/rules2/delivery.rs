//! Enumerate delivery permutations by merging identical continuations.
//! A state is the received set and the actual admission sequence. These
//! determine both the parked frames and every local slot index exactly.
use super::*;

#[derive(Default, Clone)]
pub(super) struct Inbox {
    pub seen: Set,
    pub order: Vec<Id>,
}

impl Inbox {
    pub fn deliver(&mut self, book: &mut Book, script: &[Frame], id: Id) {
        self.seen = self.seen.with(id);
        for _ in 0..=script.len() {
            let pending = self.seen - book.all();
            let Some(i) = pending.iter().find(|&i| script[i].deps.within(book.all())) else {
                return;
            };
            assert_eq!(script[i].id, i);
            book.apply(&script[i], false).unwrap();
            self.order.push(i);
        }
        panic!("wake loop exceeded frame count")
    }
}

impl Book {
    // An independent check on every MAIN prefix. Follow the control
    // graph directly, without using transfer(), external or level.
    fn crosses(&self, i: Ix) -> bool {
        let op = self.h.op(i);
        let foreign = |j| self.h.op(j).branch != op.branch;
        match op.kind {
            Kind::Undo { .. } => self.h.covers(i).iter().any(foreign),
            Kind::Revert { targets } => targets.iter().any(|t| foreign(t) || self.crosses(t)),
            _ => false,
        }
    }

    fn own_edge(&self, actor: Actor, i: Ix) -> bool {
        let op = self.h.op(i);
        actor == op.author
            && match op.kind {
                Kind::Undo { key } => actor == key.author,
                Kind::Revert { targets } => targets.iter().all(|t| self.own_edge(actor, t)),
                _ => false,
            }
    }

    fn check_main(&self, script: &[Frame]) {
        for i in self.view(self.all(), MAIN).iter() {
            if self.h.op(i).branch == MAIN || !self.h.op(i).is_control() {
                continue;
            }
            let mut approved = false;
            for (&id, e) in &self.events {
                if e.line == MAIN && e.incoming.has(i) {
                    let caps = script[id].grant.caps;
                    assert!(caps.covers(Caps::ADOPT));
                    if self.crosses(i) {
                        let required = if self.own_edge(e.author, i) {
                            Caps::UNDO_OWN
                        } else {
                            Caps::UNDO_ANY
                        };
                        assert!(caps.covers(required));
                    }
                    approved = true;
                }
            }
            assert!(approved, "no MAIN approval for {:?}", self.names[i]);
        }
    }

    pub fn text(&self, data: Set, d: Id) -> String {
        self.h
            .string(&self.h.visible(data, self.dag(Target::Doc(d)).unwrap()))
    }

    fn addresses(&self, data: Set) -> BTreeSet<Addr> {
        data.iter().map(|i| self.names[i]).collect()
    }

    fn same(&self, expected: &Self, a: Set, b: Set) {
        assert_eq!(self.addresses(a), expected.addresses(b));
        let status = |h: &Self, data: Set| {
            let s = h.h.state(data);
            (h.addresses(s.effective), h.addresses(s.undone))
        };
        assert_eq!(status(self, a), status(expected, b));
        let tree = |h: &Self, data| {
            h.h.tree(data)
                .into_iter()
                .map(|(n, e)| {
                    let node = |n| match n {
                        Node::Of(i) => Node::Of(h.names[i].0),
                        r => r,
                    };
                    (node(n), (node(e.parent), e.name))
                })
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(tree(self, a), tree(expected, b));
        for i in a.iter() {
            let addr = self.names[i];
            let j = expected.slot(addr).unwrap();
            assert_eq!(self.h.lamport(i), expected.h.lamport(j));
            assert_eq!(self.h.control(i), expected.h.control(j));
            if matches!(self.h.op(i).kind, Kind::Move { child: None, .. }) {
                let chars = |h: &Self, data, d| {
                    h.h.visible(data, Dag::Text(Some(d)))
                        .into_iter()
                        .map(|c| (h.names[c.op], c.k, h.h.value(c)))
                        .collect::<Vec<_>>()
                };
                assert_eq!(chars(self, a, i), chars(expected, b, j));
            }
        }
    }

    fn compare(&self, expected: &Self) {
        for (&i, event) in &self.events {
            let other = &expected.events[&i];
            assert_eq!(event.past, other.past);
            self.same(expected, event.incoming, other.incoming);
            if let Some(data) = event.anchor {
                self.same(expected, data, other.anchor.unwrap());
            }
            let line = event.line;
            for v in [event.past.with(i), self.all()] {
                let next = self.line_heads(v, line);
                assert_eq!(next, expected.line_heads(v, line));
                assert_eq!(self.at(line, next), Ok(self.view(v, line)));
                self.same(expected, self.view(v, line), expected.view(v, line));
            }
        }
        self.same(
            expected,
            self.view(self.all(), MAIN),
            expected.view(expected.all(), MAIN),
        );
    }
}

type Memo = BTreeMap<(Set, Vec<Id>), u64>;

fn visit(script: &[Frame], expected: &Book, book: &Book, inbox: &Inbox, memo: &mut Memo) -> u64 {
    let key = (inbox.seen, inbox.order.clone());
    if let Some(&count) = memo.get(&key) {
        return count;
    }
    // The greatest available closed subset has a direct definition,
    // independent of the wake loop and of the delivery order.
    let ready = inbox
        .seen
        .filter(|i| expected.events[&i].past.within(inbox.seen));
    assert_eq!(book.all(), ready);
    book.check_main(script);
    for id in ready.iter() {
        assert_eq!(
            book.events[&id].slots.len(),
            expected.events[&id].slots.len()
        );
    }
    let mut count = 0;
    if inbox.seen == expected.all() {
        book.compare(expected);
        count = 1;
    } else {
        for id in (expected.all() - inbox.seen).iter() {
            let mut next = book.clone();
            let mut queue = inbox.clone();
            queue.deliver(&mut next, script, id);
            count += visit(script, expected, &next, &queue, memo);
        }
    }
    memo.insert(key, count);
    count
}

pub(super) fn orders(label: &str, script: &[Frame], expected: &Book) {
    assert!(script.len() <= 12);
    let mut memo = Memo::new();
    let n = visit(script, expected, &Book::new(), &Inbox::default(), &mut memo);
    assert_eq!(n, (1..=script.len() as u64).product());
    eprintln!("{label}: {n} permutations, {} states", memo.len());
}
