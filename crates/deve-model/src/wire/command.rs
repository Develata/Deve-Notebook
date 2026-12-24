//! The flat wrapper around the existing S2 command form.
use super::*;
use crate::json::parse;
use crate::request::{
    Command, CommandBase, CommandMethod, CommandV1, EditInput, FieldError, METHOD_VERSION, Splice,
    bounds,
};
use std::ops::Range;

/// Reusable storage for command strings. A decoded call borrows it until dropped.
#[derive(Default, Debug)]
pub struct Scratch(String);

// No references into the buffer until all strings in the field have been appended.
enum Fragment<'a> {
    Borrowed(&'a str),
    Escaped(Range<usize>),
}
impl<'a> Fragment<'a> {
    fn get<'b>(&self, scratch: &'b Scratch) -> &'b str
    where
        'a: 'b,
    {
        match self {
            Self::Borrowed(s) => s,
            Self::Escaped(r) => &scratch.0[r.clone()],
        }
    }
}

impl Scratch {
    fn append<'a>(&mut self, raw: Raw<'a>) -> Result<Fragment<'a>> {
        let s = parse::string(raw)?;
        if !s.contains('\\') {
            return Ok(Fragment::Borrowed(s));
        }
        let start = self.0.len();
        parse::unescape(s, |part| self.0.push_str(part))?;
        Ok(Fragment::Escaped(start..self.0.len()))
    }
}

/// Params shared by the twelve durable methods.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandCall<'a> {
    /// Session key namespace.
    pub creating_key: SignerKey,
    /// Durable request identifier.
    pub request_id: RequestId,
    /// Claimed digest, verified at settlement.
    pub digest: Digest,
    /// Expected repository.
    pub repo: RepoId,
    /// Always 1 in this protocol.
    pub method_version: u16,
    /// Author and resolved arguments.
    pub command: CommandV1<'a>,
}

pub(super) fn bound(e: FieldError) -> Failure {
    match e {
        FieldError::InvalidParams(reason) => ParamRule::Field(reason).into(),
        FieldError::SplicesOutOfOrder(index) => Error::SplicesOutOfOrder(SpliceIndex {
            index: index as u32,
        })
        .into(),
        FieldError::AliasReserved => Error::AliasReserved(Empty {}).into(),
        FieldError::Unsupported => Failure::from(ParamRule::Unsupported).field("whole"),
    }
}

fn splice<'a, 'b>(
    raw: Raw<'a>,
    opt: Options,
    text: impl FnOnce(Raw<'a>) -> Result<&'b str>,
) -> Result<Splice<'b>> {
    let mut f = Object::new(raw)?;
    let pos = f.field("pos", opt)?;
    let len = f.field("len", opt)?;
    let text = f.with("text", text)?;
    f.finish()?;
    Ok(Splice { pos, len, text })
}

fn splices<'a>(raw: Raw<'a>, opt: Options, scratch: &'a mut Scratch) -> Result<Vec<Splice<'a>>> {
    // Finish the buffer before borrowing it. Replay the validated strings
    // to split it into slices without keeping an offset table.
    let items = decode::scan(raw, |_, item| {
        splice(item, opt, |r| {
            scratch.append(r)?;
            Ok("")
        })?;
        Ok(())
    })?;
    scratch.0.shrink_to_fit();
    let mut rest = scratch.0.as_str();
    items.map(|item| {
        splice(item, opt, |r| {
            let s = parse::string(r)?;
            if !s.contains('\\') {
                return Ok(s);
            }
            let mut len = 0;
            parse::unescape(s, |part| len += part.len())?;
            let (text, tail) = rest.split_at(len);
            rest = tail;
            Ok(text)
        })
    })
}

/// The input of a `doc.edit` from the JSON array of its splices alone, with every rule of
/// the wire. Their texts borrow `text`, or `scratch` where they had an escape. `None`: it is
/// no JSON.
pub fn read_splices<'a>(
    text: &'a str,
    scratch: &'a mut Scratch,
) -> Option<std::result::Result<EditInput<'a>, Error<'static>>> {
    let raw = parse::parse(text)?;
    scratch.0.clear();
    let read = splices(raw, Options::default(), scratch).and_then(|splices| {
        let input = EditInput::Splices(splices);
        bounds::edit(&input, false).map_err(bound)?;
        Ok(input)
    });
    Some(read.map_err(|e| e.render("splices")))
}

fn input<'a>(raw: Raw<'a>, opt: Options, scratch: &'a mut Scratch) -> Result<EditInput<'a>> {
    let (key, value) = choice(raw)?;
    let input = match (key.as_ref(), value) {
        ("whole", Some(v)) => {
            let value = scratch.append(v).map_err(|e| e.field("whole"))?;
            scratch.0.shrink_to_fit();
            EditInput::Whole(value.get(scratch))
        }
        ("splices", Some(v)) => {
            EditInput::Splices(splices(v, opt, scratch).map_err(|e| e.field("splices"))?)
        }
        _ => return Err(ParamRule::Variant.into()),
    };
    bounds::edit(&input, opt.whole_text).map_err(bound)?;
    Ok(input)
}

fn base(f: &mut Object<'_>, options: Options) -> Result<CommandBase> {
    Ok(CommandBase {
        branch: f.field("branch", options)?,
        base: f.field("base", options)?,
        intent: f.field("intent", options)?,
    })
}
fn node(f: &mut Object<'_>, options: Options) -> Result<NodeId> {
    f.with("node", |r| {
        let id = NodeId::decode(r, options)?;
        bounds::node(id).map_err(bound)?;
        Ok(id)
    })
}
fn checked<'a>(
    f: &mut Object<'a>,
    key: &'static str,
    scratch: &mut Scratch,
    check: fn(&str) -> std::result::Result<(), FieldError>,
) -> Result<Fragment<'a>> {
    f.with(key, |r| {
        let value = scratch.append(r)?;
        check(value.get(scratch)).map_err(bound)?;
        scratch.0.shrink_to_fit();
        Ok(value)
    })
}

impl<'a> CommandCall<'a> {
    pub(crate) fn read(
        method: CommandMethod,
        raw: Raw<'a>,
        opt: Options,
        scratch: &'a mut Scratch,
    ) -> Result<Self> {
        use CommandMethod::*;
        scratch.0.clear();
        let mut f = Object::new(raw)?;
        let creating_key = f.field("creating_key", opt)?;
        let request_id = f.field("request_id", opt)?;
        let digest = f.field("digest", opt)?;
        let repo = f.field("repo", opt)?;
        let method_version = f.with("method_version", |r| {
            let v = u16::decode(r, opt)?;
            if v != METHOD_VERSION {
                return Err(ParamRule::Value.into());
            }
            Ok(v)
        })?;
        let author = f.field("author", opt)?;
        let command = match method {
            DocCreate | DirCreate => {
                let parent = f.field("parent", opt)?;
                let base = base(&mut f, opt)?;
                let name = checked(&mut f, "name", scratch, bounds::tree_name)?.get(scratch);
                if method == DocCreate {
                    Command::DocCreate { parent, base, name }
                } else {
                    Command::DirCreate { parent, base, name }
                }
            }
            TreeRename => Command::TreeRename {
                node: node(&mut f, opt)?,
                base: base(&mut f, opt)?,
                name: checked(&mut f, "name", scratch, bounds::tree_name)?.get(scratch),
            },
            TreeMove | TreeRestore => {
                let node = node(&mut f, opt)?;
                let base = base(&mut f, opt)?;
                let dst = f.field("dst", opt)?;
                if method == TreeMove {
                    Command::TreeMove { node, base, dst }
                } else {
                    Command::TreeRestore { node, base, dst }
                }
            }
            TreeDelete => Command::TreeDelete {
                node: node(&mut f, opt)?,
                base: base(&mut f, opt)?,
            },
            DocEdit => Command::DocEdit {
                doc: f.field("doc", opt)?,
                base: base(&mut f, opt)?,
                merge: f.field("merge", opt)?,
                input: f.with("input", |r| input(r, opt, scratch))?,
            },
            AnchorCreate => {
                let base = base(&mut f, opt)?;
                let name = checked(&mut f, "name", scratch, bounds::anchor_name)?;
                let message = checked(&mut f, "message", scratch, bounds::anchor_message)?;
                Command::AnchorCreate {
                    base,
                    name: name.get(scratch),
                    message: message.get(scratch),
                }
            }
            UndoIntent => Command::UndoIntent {
                base: base(&mut f, opt)?,
                target_author: f.field("target_author", opt)?,
                target_intent: f.field("target_intent", opt)?,
            },
            RedoOps => Command::RedoOps {
                base: base(&mut f, opt)?,
                targets: f.field("targets", opt)?,
            },
            BranchAliasPut => Command::BranchAliasPut {
                name: checked(&mut f, "name", scratch, bounds::alias)?.get(scratch),
                expected: f.field("expected", opt)?,
                to: f.field("to", opt)?,
                intent: f.field("intent", opt)?,
            },
            BranchAliasRemove => Command::BranchAliasRemove {
                name: checked(&mut f, "name", scratch, bounds::alias)?.get(scratch),
                expected: f.field("expected", opt)?,
                intent: f.field("intent", opt)?,
            },
        };
        f.finish()?;
        let command = CommandV1::new(author, command).map_err(|_| ParamRule::Length)?;
        Ok(Self {
            creating_key,
            request_id,
            digest,
            repo,
            method_version,
            command,
        })
    }
}

impl Encode for Splice<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        encode::object(out, |o| {
            o.put("pos", &self.pos)?;
            o.put("len", &self.len)?;
            o.put("text", self.text)
        })
    }
}
impl Encode for EditInput<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        encode::object(out, |o| match self {
            Self::Splices(v) => o.put("splices", v),
            Self::Whole(t) => o.put("whole", *t),
        })
    }
}
fn emit_base(o: &mut encode::Fields, b: &CommandBase) -> io::Result<()> {
    o.put("branch", &b.branch)?;
    o.put("base", &b.base)?;
    o.put("intent", &b.intent)
}

impl Encode for CommandCall<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        use Command::*;
        encode::object(out, |o| {
            o.put("creating_key", &self.creating_key)?;
            o.put("request_id", &self.request_id)?;
            o.put("digest", &self.digest)?;
            o.put("repo", &self.repo)?;
            o.put("method_version", &self.method_version)?;
            o.put("author", &self.command.author())?;
            match self.command.command() {
                DocCreate { parent, base, name } | DirCreate { parent, base, name } => {
                    o.put("parent", parent)?;
                    emit_base(o, base)?;
                    o.put("name", *name)
                }
                TreeRename { node, base, name } => {
                    o.put("node", node)?;
                    emit_base(o, base)?;
                    o.put("name", *name)
                }
                TreeMove { node, base, dst } | TreeRestore { node, base, dst } => {
                    o.put("node", node)?;
                    emit_base(o, base)?;
                    o.put("dst", dst)
                }
                TreeDelete { node, base } => {
                    o.put("node", node)?;
                    emit_base(o, base)
                }
                DocEdit {
                    doc,
                    base,
                    merge,
                    input,
                } => {
                    o.put("doc", doc)?;
                    emit_base(o, base)?;
                    o.put("merge", merge)?;
                    o.put("input", input)
                }
                AnchorCreate {
                    base,
                    name,
                    message,
                } => {
                    emit_base(o, base)?;
                    o.put("name", *name)?;
                    o.put("message", *message)
                }
                UndoIntent {
                    base,
                    target_author,
                    target_intent,
                } => {
                    emit_base(o, base)?;
                    o.put("target_author", target_author)?;
                    o.put("target_intent", target_intent)
                }
                RedoOps { base, targets } => {
                    emit_base(o, base)?;
                    o.put("targets", targets)
                }
                BranchAliasPut {
                    name,
                    expected,
                    to,
                    intent,
                } => {
                    o.put("name", *name)?;
                    o.put("expected", expected)?;
                    o.put("to", to)?;
                    o.put("intent", intent)
                }
                BranchAliasRemove {
                    name,
                    expected,
                    intent,
                } => {
                    o.put("name", *name)?;
                    o.put("expected", expected)?;
                    o.put("intent", intent)
                }
            }
        })
    }
}
