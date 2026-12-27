//! One dispatch table for both ends of the connection.
use super::*;
use crate::request::CommandMethod;
use command::Scratch;

/// What step 9 must mark before decoding params.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    /// No mark.
    Ordinary,
    /// The one bind attempt.
    Bind,
    /// A write that cannot settle.
    Write,
    /// A write that can change the store.
    Settling,
}
impl Class {
    /// Whether this closes the bind window.
    pub const fn is_write(self) -> bool {
        matches!(self, Self::Write | Self::Settling)
    }
}

macro_rules! methods {
    ($($variant:ident => ($name:literal, $params:ty, $result:ty, $class:ident),)*) => {
        /// A recognized method before its params have been read.
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
        pub enum Method {
            /// A durable command.
            Command(CommandMethod),
            $(#[doc = $name] $variant,)*
        }
        /// A fully decoded call, without its connection-local ID.
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub enum Call<'a> {
            /// A command with its complete request wrapper.
            Command(CommandCall<'a>),
            $(#[doc = $name] $variant($params),)*
        }
        /// A successful result selected by the original call.
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub enum Reply<'a> {
            /// The result shared by all commands.
            Command(WriteAnswer),
            $(#[doc = $name] $variant($result),)*
        }
        impl Method {
            /// Match the exact method spelling once.
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$variant),)*_ => CommandMethod::from_name(name).map(Self::Command) }
            }
            /// Canonical method name.
            pub const fn name(self) -> &'static str {
                match self {Self::Command(m) => m.name(), $(Self::$variant => $name,)* }
            }
            /// The bind, write and settlement classification.
            pub const fn class(self) -> Class {
                match self {Self::Command(_) => Class::Settling, $(Self::$variant => Class::$class,)* }
            }
            pub(crate) fn call<'a>(self, raw: Raw<'a>, options: Options, scratch: &'a mut Scratch) -> Result<Call<'a>> {
                Ok(match self {
                    Self::Command(m) => Call::Command(CommandCall::read(m, raw, options, scratch)?),
                    $(Self::$variant => Call::$variant(<$params>::decode(raw, options)?),)*
                })
            }
            pub(crate) fn result<'a>(self, raw: Raw<'a>) -> Result<Reply<'a>> {
                let options = Options::default();
                Ok(match self {
                    Self::Command(_) => Reply::Command(WriteAnswer::decode(raw, options)?),
                    $(Self::$variant => Reply::$variant(<$result>::decode(raw, options)?),)*
                })
            }
        }
        impl Call<'_> {
            /// Method determined by the decoded arguments.
            pub fn method(&self) -> Method {
                match self {
                    Self::Command(c) => Method::Command(c.command.command().command_method()),
                    $(Self::$variant(_) => Method::$variant,)*
                }
            }
        }
        impl Encode for Call<'_> {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                match self {Self::Command(c) => c.write_json(out), $(Self::$variant(p) => p.write_json(out),)* }
            }
        }
        impl Encode for Reply<'_> {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                match self {Self::Command(c) => c.write_json(out), $(Self::$variant(p) => p.write_json(out),)* }
            }
        }
    }
}

methods! {
    EntrySubmit => ("entry.submit", EntrySubmit, WriteAnswer, Settling),
    WriteBegin => ("write.begin", WriteBegin, Upload, Write),
    WritePart => ("write.part", WritePart<'a>, Received, Ordinary),
    WriteFinish => ("write.finish", WriteFinish, WriteAnswer, Settling),
    WriteAbort => ("write.abort", WriteAbort, Empty, Ordinary),
    FrontierBegin => ("frontier.begin", FrontierBegin, Upload, Ordinary),
    FrontierPart => ("frontier.part", FrontierPart<'a>, Received, Ordinary),
    FrontierFinish => ("frontier.finish", FrontierFinish, FrontierFinishResult, Ordinary),
    FrontierAbort => ("frontier.abort", FrontierAbort, Empty, Ordinary),
    RequestStatus => ("request.status", RequestStatus, RequestStatusResult, Ordinary),
    RequestDetail => ("request.detail", RequestDetail, RequestDetailResult, Ordinary),
    RequestMissing => ("request.missing", RequestMissing, RequestMissingResult, Ordinary),
    TreeList => ("tree.list", TreeList, TreeListResult<'a>, Ordinary),
    TreeResolve => ("tree.resolve", TreeResolve, TreeResolveResult, Ordinary),
    ViewGet => ("view.get", ViewGet, ViewGetResult<'a>, Ordinary),
    ViewCheckout => ("view.checkout", ViewCheckout, ViewCheckoutResult<'a>, Ordinary),
    HistoryList => ("history.list", HistoryList, HistoryListResult<'a>, Ordinary),
    AnchorList => ("anchor.list", AnchorList<'a>, AnchorListResult<'a>, Ordinary),
    IdentityGrants => ("identity.grants", IdentityGrants, IdentityGrantsResult<'a>, Ordinary),
    BranchAliasList => ("branch.alias.list", BranchAliasList, BranchAliasListResult<'a>, Ordinary),
    BranchAliasResolve => ("branch.alias.resolve", BranchAliasResolve<'a>, BranchAliasResolveResult, Ordinary),
    FrontierHeads => ("frontier.heads", FrontierHeads, FrontierHeadsResult, Ordinary),
    ViewInclusion => ("view.inclusion", ViewInclusion, ViewInclusionResult, Ordinary),
    Hello => ("hello", Hello<'a>, HelloResult, Ordinary),
    SessionBind => ("session.bind", SessionBind, SessionBindResult, Bind),
    RepoStatus => ("repo.status", Empty, RepoStatusResult, Ordinary),
    FolderAttach => ("folder.attach", FolderAttach, FolderAttachment, Write),
    FolderDetach => ("folder.detach", Empty, FolderDetached, Write),
    FolderStatus => ("folder.status", Empty, FolderStatusResult, Ordinary),
    FolderScan => ("folder.scan", FolderScan, FolderScanResult, Write),
    FolderResume => ("folder.resume", FolderTarget, Empty, Write),
    FolderRestore => ("folder.restore", FolderTarget, Empty, Write),
    FolderMove => ("folder.move", FolderPath, Empty, Write),
    FolderKept => ("folder.kept", FolderOffset, FolderKeptPage, Ordinary),
    FolderExport => ("folder.kept.export", FolderExport, FolderBlock, Ordinary),
    FolderDiscard => ("folder.kept.discard", FolderCopy, Empty, Write),
    FolderCandidates => ("folder.candidates", FolderOffset, FolderCandidatePage, Ordinary),
    FolderCandidateShow => ("folder.candidates.show", FolderShowCandidate, FolderBlock, Ordinary),
    FolderMarks => ("folder.marks", FolderMarks, FolderMarkPage, Ordinary),
    FolderMarkShow => ("folder.marks.show", FolderShowMark, FolderBlock, Ordinary),
    FolderMarkClear => ("folder.marks.clear", FolderMarkId, Empty, Write),
    FolderProblems => ("folder.status.page", FolderOffset, FolderProblemPage, Ordinary),
    FolderForget => ("folder.forget", FolderForget, Empty, Write),
    StreamOpen => ("stream.open", StreamOpen, Subscription, Ordinary),
    StreamResume => ("stream.resume", StreamResume, Subscription, Ordinary),
    StreamAck => ("stream.ack", StreamAck, Empty, Ordinary),
    StreamClose => ("stream.close", StreamClose, Empty, Ordinary),
}
