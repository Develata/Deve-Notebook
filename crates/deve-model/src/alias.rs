use crate::BranchId;
use sha2::{Digest, Sha256};

/// P5 owner item 12(b). Hash the alias table in strictly increasing UTF-8
/// byte order. Each row contributes a big-endian u32 name length, the name
/// bytes and the raw branch ID. An omitted `main` is inserted in order.
///
/// Returns `None` for unsorted or duplicate names, a name longer than u32
/// bytes, or an explicit `main` bound to anything except [`BranchId::MAIN`].
pub fn alias_fingerprint<'a>(
    rows: impl IntoIterator<Item = (&'a str, BranchId)>,
) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut append = |name: &str, branch: BranchId| {
        hash.update(u32::try_from(name.len()).ok()?.to_be_bytes());
        hash.update(name.as_bytes());
        hash.update(branch.0);
        Some(())
    };
    let mut previous = None;
    let mut main_pending = true;
    for (name, branch) in rows {
        if previous.is_some_and(|prior| prior >= name) {
            return None;
        }
        previous = Some(name);
        if name == "main" && branch != BranchId::MAIN {
            return None;
        }
        if main_pending && name > "main" {
            append("main", BranchId::MAIN)?;
        }
        main_pending = name < "main";
        append(name, branch)?;
    }
    if main_pending {
        append("main", BranchId::MAIN)?;
    }
    Some(hash.finalize().into())
}
