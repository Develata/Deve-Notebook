//! What the root key signs once the repository is there: `grant` and `revoke`.

use super::{
    at, digits32, flag, group, hex,
    owner::{Key, Owner, label, with_key},
    version_at,
    write::writes,
};
use crate::cli::error::Failure;
use clap::{Arg, ArgAction, ArgMatches, Command as Clap, value_parser};
use deve_ledger::MAX_LABEL_LEN;
use deve_model::{
    ActorId, ActorKind, BranchId, Caps, OpId, ProposalScope, RevocationReason, SignerKey,
};
use std::collections::{BTreeSet, HashSet};

/// What is to be signed.
#[derive(Debug, Eq, PartialEq)]
pub enum Sign {
    /// A grant.
    Grant(Granted),
    /// The revocation of one grant.
    RevokeGrant {
        /// The grant.
        grant: OpId,
        /// Why.
        reason: RevocationReason,
    },
    /// The revocation of every grant of a device.
    RevokeDevice {
        /// The device.
        device: SignerKey,
        /// Why.
        reason: RevocationReason,
        /// In as many requests as it takes.
        batch: bool,
    },
}

/// The rights of a grant, as its user named them.
#[derive(Debug, Eq, PartialEq)]
pub struct Granted {
    /// Who gets them.
    pub device: SignerKey,
    /// For whom the device may write.
    pub authors: Vec<Named>,
    /// Whether they hold on the main branch.
    pub main: bool,
    /// On which proposal branches they hold.
    pub proposals: ProposalScope,
    /// What may be done.
    pub caps: Caps,
    /// For how many seconds. 0 is for good.
    pub lease: u64,
    /// What the device is called.
    pub label: String,
}

impl Granted {
    /// The narrow grant offered when attaching a device without
    /// an editor. It never grants a second person or permission to undo.
    pub fn editor(device: SignerKey, actor: Option<ActorId>) -> Self {
        Self {
            device,
            authors: vec![Named {
                actor,
                kind: ActorKind::ExternalEditor,
                label: None,
            }],
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(Caps::TEXT | Caps::TREE),
            lease: 0,
            label: "folder-editor".into(),
        }
    }
}

/// An author of a grant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Named {
    /// Its ID. `None`: a new one is drawn.
    pub actor: Option<ActorId>,
    /// What it is.
    pub kind: ActorKind,
    /// What it is called. Only an external editor may do without, and is called as the
    /// device then.
    pub label: Option<String>,
}

/// In the order in which the wire names them.
const KINDS: [(&str, ActorKind); 5] = [
    ("person", ActorKind::Person),
    ("agent", ActorKind::Agent),
    ("external_editor", ActorKind::ExternalEditor),
    ("plugin", ActorKind::Plugin),
    ("peer", ActorKind::Peer),
];

const REASONS: [(&str, RevocationReason); 2] = [
    ("revoked", RevocationReason::Revoked),
    ("lease_expired", RevocationReason::LeaseExpired),
];

/// The names of the capabilities, and their bits.
pub const CAPS: [(&str, u16); 5] = [
    ("text", Caps::TEXT),
    ("tree", Caps::TREE),
    ("undo_own", Caps::UNDO_OWN),
    ("undo_any", Caps::UNDO_ANY),
    ("anchor", Caps::ANCHOR),
];

/// The value of a name, or the names there are.
fn of<T: Copy, const N: usize>(names: [(&str, T); N], text: &str) -> Result<T, String> {
    let found = names.iter().find(|(name, _)| *name == text);
    found.map(|(_, value)| *value).ok_or_else(|| {
        let names = names.map(|(name, _)| name).join(", ");
        format!("expected one of {names}, and not {text:?}")
    })
}

/// `ACTOR:KIND[:LABEL]`. A label can hold a colon.
fn named(text: &str) -> Result<Named, String> {
    let mut parts = text.splitn(3, ':');
    let actor = match parts.next().expect("the first part") {
        "new" => None,
        id => Some(
            hex(id)
                .map(ActorId)
                .ok_or("the actor is new, or 64 hexadecimal digits")?,
        ),
    };
    if actor == Some(ActorId::ROOT) {
        return Err("no grant names the root's own actor".to_owned());
    }
    let kind = parts
        .next()
        .ok_or("the kind is missing: ACTOR:KIND:LABEL")?;
    let kind = of(KINDS, kind)?;
    let label = parts.next().map(str::to_owned);
    match &label {
        None if kind != ActorKind::ExternalEditor => {
            Err("only an external_editor may go without a label: ACTOR:KIND:LABEL".to_owned())
        }
        Some(label) if label.is_empty() || label.len() > MAX_LABEL_LEN => {
            Err(format!("a label has 1 to {MAX_LABEL_LEN} bytes"))
        }
        _ => Ok(Named { actor, kind, label }),
    }
}

fn caps(text: &str) -> Result<Caps, String> {
    let mut caps = 0;
    for name in text.split(',') {
        caps |= of(CAPS, name)?;
    }
    let caps = Caps(caps);
    match caps.contains(Caps::UNDO_ANY) && !caps.contains(Caps::UNDO_OWN) {
        true => Err("undo_any needs undo_own".to_owned()),
        false => Ok(caps),
    }
}

fn proposals(text: &str) -> Result<ProposalScope, &'static str> {
    const FORMS: &str = "expected none, any or ID,ID,…, with 32 hexadecimal digits for each branch";
    Ok(match text {
        "none" => ProposalScope::None,
        "any" => ProposalScope::Any,
        ids => {
            let ids: Option<BTreeSet<_>> = ids.split(',').map(|id| hex(id).map(BranchId)).collect();
            let ids = ids.ok_or(FORMS)?;
            if ids.contains(&BranchId::MAIN) {
                return Err("the main branch is no proposal: it is granted without --no-main");
            }
            ProposalScope::List(ids.into_iter().collect())
        }
    })
}

/// The command, if it is one of these.
pub fn govern(
    group: &str,
    name: &str,
    args: &ArgMatches,
    key: impl FnOnce() -> Key,
) -> Result<Option<Owner>, Failure> {
    let id = |name| *args.get_one::<[u8; 32]>(name).expect("required");
    let reason = || *args.get_one("reason").expect("it has a default");
    let sign = match (group, name) {
        ("grant", _) => Sign::Grant(granted(args)?),
        ("revoke", "grant") => Sign::RevokeGrant {
            grant: OpId(id("ID")),
            reason: reason(),
        },
        ("revoke", "device") => Sign::RevokeDevice {
            device: SignerKey(id("KEY")),
            reason: reason(),
            batch: args.get_flag("batch"),
        },
        _ => return Ok(None),
    };
    Ok(Some(Owner::Govern {
        key: key(),
        sign,
        at: at(args),
        new_action: args.get_flag("new-action"),
    }))
}

fn granted(args: &ArgMatches) -> Result<Granted, Failure> {
    let authors: Vec<Named> = args
        .get_many("author")
        .expect("required")
        .cloned()
        .collect();
    let mut actors = HashSet::new();
    if !authors
        .iter()
        .filter_map(|author| author.actor)
        .all(|actor| actors.insert(actor))
    {
        return Err(Failure::usage("one actor is named twice"));
    }
    let granted = Granted {
        device: SignerKey(*args.get_one("device").expect("required")),
        authors,
        main: !args.get_flag("no-main"),
        proposals: args
            .get_one::<ProposalScope>("proposals")
            .expect("it has a default")
            .clone(),
        caps: *args.get_one("caps").expect("required"),
        lease: args.get_one("lease").copied().unwrap_or(0),
        label: args.get_one::<String>("label").expect("required").clone(),
    };
    if !granted.main && granted.proposals == ProposalScope::None {
        return Err(Failure::usage(
            "--no-main and --proposals none leave no branch to write to",
        ));
    }
    Ok(granted)
}

/// An ID or a key that stands in the line without a name.
fn positional(name: &'static str) -> Arg {
    let mut arg = digits32(name).required(true);
    arg = arg.long(None).value_name(name);
    arg
}

fn revokes(name: &'static str) -> Clap {
    with_key(writes(name))
        .arg(
            Arg::new("reason")
                .long("reason")
                .value_name("REASON")
                .value_parser(|text: &str| of(REASONS, text))
                .default_value("revoked")
                .help("revoked, or lease_expired"),
        )
        .arg(version_at())
}

pub fn tree() -> [Clap; 2] {
    let grant = with_key(writes("grant"))
        .about("Let a device write")
        .arg(
            digits32("device")
                .required(true)
                .help("The device's whole key, as `deve init --adopt` prints it there"),
        )
        .arg(
            Arg::new("author")
                .long("author")
                .value_name("ACTOR:KIND[:LABEL]")
                .value_parser(named)
                .action(ArgAction::Append)
                .required(true)
                .help(
                    "For whom it may write, once or more. ACTOR is an ID, or new. KIND is \
                     person, agent, external_editor, plugin or peer, and is signed for good",
                ),
        )
        .arg(
            Arg::new("caps")
                .long("caps")
                .value_name("LIST")
                .value_parser(caps)
                .required(true)
                .help("What it may do: text, tree, undo_own, undo_any and anchor, with commas"),
        )
        .arg(
            label("label")
                .required(true)
                .help("What the device is called"),
        )
        .arg(flag("no-main").help("Not on the main branch"))
        .arg(
            Arg::new("proposals")
                .long("proposals")
                .value_name("none|any|ID,…")
                .value_parser(proposals)
                .default_value("any")
                .help("On which proposal branches"),
        )
        .arg(
            Arg::new("lease")
                .long("lease")
                .value_name("SECONDS")
                .value_parser(value_parser!(u64).range(1..))
                .help("For how long from now on, for good by default"),
        )
        .arg(version_at());
    let revoke = group("revoke", "Take rights away")
        .subcommand(
            revokes("grant")
                .about("Those of one grant")
                .arg(positional("ID").help("The grant, as `deve identity grants` lists it")),
        )
        .subcommand(
            revokes("device")
                .about("Every right that a device has")
                .arg(positional("KEY").help("The device's whole key"))
                .arg(flag("batch").help(
                    "In as many requests as it takes, for more grants than fit one. Between \
                     them the device keeps a part of its rights",
                )),
        );
    [grant, revoke]
}

#[cfg(test)]
mod tests {
    use super::super::tests::{owned, wrong};
    use super::*;
    use crate::session::Version;

    fn signs(line: &str) -> Sign {
        match owned(line) {
            Owner::Govern { sign, .. } => sign,
            other => panic!("{line}: {other:?}"),
        }
    }

    fn named(actor: Option<u8>, kind: ActorKind, label: Option<&str>) -> Named {
        Named {
            actor: actor.map(|n| ActorId([n; 32])),
            kind,
            label: label.map(str::to_owned),
        }
    }

    const GRANT: &str = "grant --root /r --device";

    #[test]
    fn a_grant_says_all_that_is_signed() {
        let (device, actor) = ("0b".repeat(32), "0a".repeat(32));
        let line =
            format!("{GRANT} {device} --author {actor}:person:P:q --caps text,tree --label L");
        let whole = |granted: &dyn Fn(&mut Granted)| {
            let mut grant = Granted {
                device: SignerKey([0x0b; 32]),
                authors: vec![named(Some(0x0a), ActorKind::Person, Some("P:q"))],
                main: true,
                proposals: ProposalScope::Any,
                caps: Caps(Caps::TEXT | Caps::TREE),
                lease: 0,
                label: "L".to_owned(),
            };
            granted(&mut grant);
            Sign::Grant(grant)
        };
        assert_eq!(signs(&line), whole(&|_| {}));
        let branches = [2, 1, 2].map(|n| format!("{n:02x}").repeat(16)).join(",");
        for (more, change) in [
            (
                "--author new:external_editor --author new:agent:A",
                &(|grant: &mut Granted| {
                    grant
                        .authors
                        .push(named(None, ActorKind::ExternalEditor, None));
                    grant.authors.push(named(None, ActorKind::Agent, Some("A")));
                }) as &dyn Fn(&mut Granted),
            ),
            ("--no-main", &|grant| grant.main = false),
            ("--proposals none --lease 5", &|grant| {
                grant.proposals = ProposalScope::None;
                grant.lease = 5;
            }),
            (&format!("--proposals {branches}"), &|grant| {
                let ids = [1, 2].map(|n| BranchId([n; 16]));
                grant.proposals = ProposalScope::List(ids.into());
            }),
        ] {
            assert_eq!(signs(&format!("{line} {more}")), whole(change), "{more}");
        }
        let govern = owned(&format!("{line} --at anchor:{actor} --new-action"));
        let Owner::Govern { at, new_action, .. } = govern else {
            panic!("{govern:?}")
        };
        assert_eq!((at, new_action), (Version::Anchor(OpId([0x0a; 32])), true));
    }

    #[test]
    fn what_is_not_said_is_not_signed() {
        let (device, actor) = ("0b".repeat(32), "0a".repeat(32));
        let person = format!("--author {actor}:person:P");
        let author = |author: &str| format!("--author {author} --caps text --label L");
        let main = "00".repeat(16);
        for (rest, said) in [
            (person.clone(), "--caps"),
            (format!("{person} --caps text"), "--label"),
            (format!("{person} --label L"), "--caps"),
            ("--caps text --label L".to_owned(), "--author"),
            (author(&actor), "kind"),
            (author(&format!("{actor}:person")), "label"),
            (author(&format!("{actor}:person:")), "label"),
            (author("new:external_editor:"), "label"),
            (author(&format!("new:person:{}", "p".repeat(129))), "label"),
            (author("new:editor:E"), "external_editor"),
            (author("0a:person:P"), "digits"),
            (author(&format!("{}:person:P", "00".repeat(32))), "root"),
            (
                format!("{person} {}", author(&format!("{actor}:agent:A"))),
                "twice",
            ),
            (format!("{person} --label L --caps"), "--caps"),
            (format!("{person} --label L --caps all"), "undo_own"),
            (
                format!("{person} --label L --caps text,undo_any"),
                "undo_own",
            ),
            (format!("{person} --label L --caps text,"), "undo_own"),
            (
                format!("{person} --caps text --label {}", "l".repeat(129)),
                "label",
            ),
            (
                format!("{person} --caps text --label L --no-main --proposals none"),
                "no branch",
            ),
            (
                format!("{person} --caps text --label L --proposals {main}"),
                "main",
            ),
            (
                format!("{person} --caps text --label L --proposals 01"),
                "digits",
            ),
            (
                format!("{person} --caps text --label L --lease 0"),
                "--lease",
            ),
        ] {
            let (_, _, text) = wrong(&format!("{GRANT} {device} {rest} --store /s"));
            assert!(text.contains(said), "{rest}: {text}");
        }
        wrong(&format!(
            "{GRANT} 0b {person} --caps text --label L --store /s"
        ));
        wrong(&format!(
            "grant --device {device} {person} --caps text --label L --store /s"
        ));
    }

    #[test]
    fn the_revocations() {
        let id = "0a".repeat(32);
        let (grant, device) = (OpId([0x0a; 32]), SignerKey([0x0a; 32]));
        for (line, sign) in [
            (
                format!("revoke grant {id} --root /r"),
                Sign::RevokeGrant {
                    grant,
                    reason: RevocationReason::Revoked,
                },
            ),
            (
                format!("revoke device --reason lease_expired {id} --root /r"),
                Sign::RevokeDevice {
                    device,
                    reason: RevocationReason::LeaseExpired,
                    batch: false,
                },
            ),
            (
                format!("revoke device {id} --root /r --batch"),
                Sign::RevokeDevice {
                    device,
                    reason: RevocationReason::Revoked,
                    batch: true,
                },
            ),
        ] {
            assert_eq!(signs(&line), sign, "{line}");
        }
        for line in [
            "revoke --root /r".to_owned(),
            "revoke grant --root /r".to_owned(),
            format!("revoke grant {id}"),
            format!("revoke grant {id} --root /r --batch"),
            format!("revoke grant {id} {id} --root /r"),
            format!("revoke device {id} --root /r --reason lost"),
            "revoke device 0a --root /r".to_owned(),
        ] {
            wrong(&format!("{line} --store /s"));
        }
    }
}
