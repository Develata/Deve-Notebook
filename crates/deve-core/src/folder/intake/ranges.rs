//! Compare the identities of two visits, including incomparable ones.
//! MAIN contains both. Its named diff gives the runs each had. Ask for
//! characters only on the intervals where those two run sets differ.
use super::*;
use crate::folder::base::{Error as BaseError, Piece};
use deve_ledger::store::{TextView, codec::Run};

type Checked<T> = std::result::Result<T, BaseError>;

pub(super) struct Visible {
    order: Vec<Run>,
    sorted: Vec<usize>,
}

pub(super) fn delta(main: &TextView, heads: &Frontier) -> Checked<Vec<DiffRun>> {
    // This method only walks an already loaded replica. The heads
    // here came from a local visit, not the store's tip. An unknown
    // head invalidates the visit. Actual database errors propagate at
    // read time through the ordinary store failure path.
    main.diff_since_named(heads).map_err(|_| BaseError::Invalid)
}

impl Visible {
    fn new(order: Vec<Run>) -> Self {
        let mut sorted = (0..order.len()).collect::<Vec<_>>();
        sorted.sort_unstable_by_key(|&i| (order[i].op, order[i].offset));
        Self { order, sorted }
    }

    pub(super) fn at(main: &TextView, heads: &Frontier) -> Checked<Self> {
        let mut order = Vec::new();
        let mut cursor = 0;
        for difference in delta(main, heads)? {
            match difference {
                DiffRun::Same { len } => {
                    order.extend(
                        main.visible_runs_in(cursor..cursor + len)
                            .map(|(op, offset, len)| Run { op, offset, len }),
                    );
                    cursor += len;
                }
                DiffRun::New { len } => cursor += len,
                DiffRun::Lost { first, len } => {
                    let first = first.ok_or(BaseError::Invalid)?;
                    order.push(Run {
                        op: first.op,
                        offset: first.offset,
                        len,
                    });
                }
            }
        }
        if cursor != main.visible_len() {
            return Err(BaseError::Invalid);
        }
        Ok(Self::new(order))
    }

    fn only(
        &self,
        other: &Self,
        came: bool,
        result: &mut Vec<Piece>,
        append: &mut impl FnMut(Run, &mut String) -> Checked<()>,
    ) -> Checked<()> {
        let mut pos = 0;
        let mut piece = None;
        for run in &self.order {
            let end = run.offset + run.len;
            let mut offset = run.offset;
            let mut add = |start, until, piece: &mut Option<Piece>| -> Checked<()> {
                let change = piece.get_or_insert_with(|| Piece {
                    came,
                    start: pos + (start - run.offset),
                    value: String::new(),
                    runs: Vec::new(),
                });
                let part = Run {
                    op: run.op,
                    offset: start,
                    len: until - start,
                };
                append(part, &mut change.value)?;
                if let Some(last) = change.runs.last_mut()
                    && last.op == part.op
                    && last.offset + last.len == start
                {
                    last.len += part.len;
                } else {
                    change.runs.push(part);
                }
                Ok(())
            };
            let from = other.sorted.partition_point(|&i| {
                let r = other.order[i];
                (r.op, r.offset + r.len) <= (run.op, offset)
            });
            for &i in &other.sorted[from..] {
                let common = other.order[i];
                if common.op != run.op || common.offset >= end {
                    break;
                }
                if offset < common.offset {
                    add(offset, common.offset, &mut piece)?;
                }
                if let Some(p) = piece.take() {
                    result.push(p);
                }
                offset = (common.offset + common.len).min(end);
                if offset == end {
                    break;
                }
            }
            if offset < end {
                add(offset, end, &mut piece)?;
            }
            pos += run.len;
        }
        if let Some(p) = piece {
            result.push(p);
        }
        Ok(())
    }

    pub(super) fn pieces(&self, older: &Self, main: &TextView) -> Checked<Vec<Piece>> {
        let mut out = Vec::new();
        let mut append = |r: Run, s: &mut String| {
            let (_, chars) = main
                .text_of(r.op, r.offset, r.len)
                .ok_or(BaseError::Invalid)?;
            s.extend(chars);
            Ok(())
        };
        self.only(older, true, &mut out, &mut append)?;
        older.only(self, false, &mut out, &mut append)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::base::Text;
    use deve_model::OpId;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    type Event = (char, u8, bool);
    fn version(data: &[Event], mask: u8) -> (Visible, Text) {
        let mut runs = Vec::<Run>::new();
        let mut text = String::new();
        for (i, &(ch, vis, split)) in data.iter().enumerate() {
            if vis & mask == 0 {
                continue;
            }
            text.push(ch);
            let offset = (i % 32) as u32;
            let op = OpId::from_u64((1 + i / 32) as u64);
            if let Some(last) = runs.last_mut()
                && !split
                && last.op == op
                && last.offset + last.len == offset
            {
                last.len += 1;
            } else {
                runs.push(Run { op, offset, len: 1 });
            }
        }
        let value = Text::new(text, runs.iter().copied()).unwrap();
        (Visible::new(runs), value)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]
        #[test]
        fn interval_subtraction_matches_character_sets(
            events in prop::collection::vec((any::<char>(),0u8..4,any::<bool>()),0..193)
        ){
            let (a,after)=version(&events,1);
            let (b,before)=version(&events,2);
            let mut indexed=BTreeMap::new();
            for (i,chunk) in events.chunks(32).enumerate(){
                indexed.insert(OpId::from_u64(1+i as u64),chunk);
            }
            let mut loaded=0u32;
            let mut read=|r:Run,text:&mut String|{
                loaded+=r.len;
                let slice=&indexed[&r.op][r.offset as usize..][..r.len as usize];
                text.extend(slice.iter().map(|x|x.0));
                Ok(())
            };
            let mut actual=Vec::new();
            a.only(&b,true,&mut actual,&mut read).unwrap();
            b.only(&a,false,&mut actual,&mut read).unwrap();
            let expected=after.news(&before);
            prop_assert_eq!(loaded as usize,events.iter().filter(|e|e.1==1||e.1==2).count());
            prop_assert_eq!(expected.len(),actual.len());
            for (a,b) in actual.into_iter().zip(expected){
                prop_assert_eq!((a.came,a.start,a.value,a.runs),(b.came,b.start,b.value,b.runs));
            }
        }
    }
}
