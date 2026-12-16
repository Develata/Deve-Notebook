use deve_ledger::{AnchorFault, Error, Hold, Malformed, Rejection, Unauthorized};
use deve_model::code::{Code, InvalidParamsReason};

#[test]
fn command_all_b5_receipt_code_names_match_ledger() {
    macro_rules! check {
        ($code:expr, $name:expr) => {{
            let name = $name;
            assert_eq!($code.name(), name);
            assert_eq!(Code::from_recorded_name(name.as_ref()), Some($code));
        }};
    }
    check!(
        Code::MalformedFraming,
        Error::from(Malformed::Framing).to_string()
    );
    check!(
        Code::MalformedRules,
        Error::from(Malformed::Rules).to_string()
    );
    check!(
        Code::MalformedSize,
        Error::from(Malformed::Size).to_string()
    );
    check!(
        Code::MalformedTrailing,
        Error::from(Malformed::Trailing).to_string()
    );
    check!(
        Code::MalformedCombination,
        Error::from(Malformed::Combination).to_string()
    );
    check!(
        Code::MalformedDeps,
        Error::from(Malformed::Deps).to_string()
    );
    check!(
        Code::MalformedUndoTarget,
        Error::from(Malformed::UndoTarget).to_string()
    );
    check!(
        Code::MalformedAnchorName,
        Error::from(Malformed::AnchorName).to_string()
    );
    check!(
        Code::MalformedAuthors,
        Error::from(Malformed::Authors).to_string()
    );
    check!(
        Code::MalformedScope,
        Error::from(Malformed::Scope).to_string()
    );
    check!(
        Code::MalformedCaps,
        Error::from(Malformed::Caps).to_string()
    );
    check!(
        Code::MalformedGrantee,
        Error::from(Malformed::Grantee).to_string()
    );
    check!(
        Code::MalformedRepo,
        Error::from(Malformed::Repo).to_string()
    );
    check!(
        Code::MalformedTarget,
        Error::from(Malformed::Target).to_string()
    );
    check!(
        Code::MalformedBranch,
        Error::from(Malformed::Branch).to_string()
    );
    check!(
        Code::MalformedSigner,
        Error::from(Malformed::Signer).to_string()
    );
    check!(
        Code::MalformedAuthor,
        Error::from(Malformed::Author).to_string()
    );
    check!(
        Code::MalformedGrant,
        Error::from(Malformed::Grant).to_string()
    );
    check!(
        Code::MalformedIntent,
        Error::from(Malformed::Intent).to_string()
    );
    check!(
        Code::MalformedParents,
        Error::from(Malformed::Parents).to_string()
    );
    check!(
        Code::MalformedAuthDeps,
        Error::from(Malformed::AuthDeps).to_string()
    );
    check!(
        Code::MalformedPayload,
        Error::from(Malformed::Payload).to_string()
    );
    check!(Code::MalformedPos, Error::from(Malformed::Pos).to_string());
    check!(
        Code::MalformedText,
        Error::from(Malformed::Text).to_string()
    );
    check!(Code::MalformedLen, Error::from(Malformed::Len).to_string());
    check!(
        Code::MalformedChild,
        Error::from(Malformed::Child).to_string()
    );
    check!(
        Code::MalformedNodeKind,
        Error::from(Malformed::NodeKind).to_string()
    );
    check!(
        Code::MalformedNewParent,
        Error::from(Malformed::NewParent).to_string()
    );
    check!(
        Code::MalformedName,
        Error::from(Malformed::Name).to_string()
    );
    check!(
        Code::MalformedTargetAuthor,
        Error::from(Malformed::TargetAuthor).to_string()
    );
    check!(
        Code::MalformedTargetIntent,
        Error::from(Malformed::TargetIntent).to_string()
    );
    check!(
        Code::MalformedTargets,
        Error::from(Malformed::Targets).to_string()
    );
    check!(
        Code::MalformedMessage,
        Error::from(Malformed::Message).to_string()
    );
    check!(
        Code::MalformedFrontier,
        Error::from(Malformed::Frontier).to_string()
    );
    check!(
        Code::MalformedActorKind,
        Error::from(Malformed::ActorKind).to_string()
    );
    check!(
        Code::MalformedLabel,
        Error::from(Malformed::Label).to_string()
    );
    check!(
        Code::MalformedMain,
        Error::from(Malformed::Main).to_string()
    );
    check!(
        Code::MalformedProposals,
        Error::from(Malformed::Proposals).to_string()
    );
    check!(
        Code::MalformedLeaseTerm,
        Error::from(Malformed::LeaseTerm).to_string()
    );
    check!(
        Code::MalformedEnrolment,
        Error::from(Malformed::Enrolment).to_string()
    );
    check!(
        Code::MalformedReason,
        Error::from(Malformed::Reason).to_string()
    );
    check!(
        Code::UnsupportedRules,
        Error::UnsupportedRules(2).to_string()
    );
    check!(Code::ReservedKind, Error::ReservedKind(2).to_string());
    check!(Code::InvalidRevert, Error::InvalidRevert.to_string());
    check!(Code::EmptyOperation, Error::EmptyOperation.to_string());
    check!(Code::InvalidName, Error::InvalidName.to_string());
    check!(Code::ReservedNode, Error::ReservedNode.to_string());
    check!(Code::WrongRepository, Error::WrongRepository.to_string());
    check!(Code::BadSignature, Error::BadSignature.to_string());
    check!(Code::DependsOnRejected, Rejection::DependsOnRejected.name());
    check!(
        Code::RulesVersionRegression,
        Rejection::RulesVersionRegression.name()
    );
    check!(Code::WrongParentDag, Rejection::WrongParentDag.name());
    check!(Code::BranchViolation, Rejection::BranchViolation.name());
    check!(Code::UnknownDocument, Rejection::UnknownDocument.name());
    check!(Code::InvalidRevocation, Rejection::InvalidRevocation.name());
    check!(
        Code::InvalidAnchorNotInPast,
        Rejection::InvalidAnchor(AnchorFault::NotInPast).name()
    );
    check!(
        Code::InvalidAnchorNotAntichain,
        Rejection::InvalidAnchor(AnchorFault::NotAntichain).name()
    );
    check!(
        Code::InvalidAnchorNotVisible,
        Rejection::InvalidAnchor(AnchorFault::NotVisible).name()
    );
    check!(
        Code::UnauthorizedRootOnly,
        Rejection::Unauthorized(Unauthorized::RootOnly).name()
    );
    check!(
        Code::UnauthorizedRootCannotWrite,
        Rejection::Unauthorized(Unauthorized::RootCannotWrite).name()
    );
    check!(
        Code::UnauthorizedGrantNotInPast,
        Rejection::Unauthorized(Unauthorized::GrantNotInPast).name()
    );
    check!(
        Code::UnauthorizedNotAGrant,
        Rejection::Unauthorized(Unauthorized::NotAGrant).name()
    );
    check!(
        Code::UnauthorizedSignerMismatch,
        Rejection::Unauthorized(Unauthorized::SignerMismatch).name()
    );
    check!(
        Code::UnauthorizedAuthorNotGranted,
        Rejection::Unauthorized(Unauthorized::AuthorNotGranted).name()
    );
    check!(
        Code::UnauthorizedBranchNotGranted,
        Rejection::Unauthorized(Unauthorized::BranchNotGranted).name()
    );
    check!(
        Code::UnauthorizedCapabilityNotGranted,
        Rejection::Unauthorized(Unauthorized::CapabilityNotGranted).name()
    );
    check!(
        Code::UnauthorizedRevoked,
        Rejection::Unauthorized(Unauthorized::Revoked).name()
    );
    check!(Code::OutOfRange, Rejection::OutOfRange.name());
    check!(Code::EmptyUndo, Rejection::EmptyUndo.name());
    check!(Code::UnknownNode, Rejection::UnknownNode.name());
    check!(Code::NotADirectory, Rejection::NotADirectory.name());
    check!(Code::DependsOnHeld, Hold::DependsOnHeld.name());
    check!(Code::CapacityExceeded, Hold::CapacityExceeded.name());
    assert_eq!(Code::InvalidRevert.name(), Rejection::InvalidRevert.name());
    assert_eq!(
        InvalidParamsReason::ReservedNode.name(),
        Error::ReservedNode.to_string()
    );
    assert_eq!(
        InvalidParamsReason::InvalidName.name(),
        Error::InvalidName.to_string()
    );
}
