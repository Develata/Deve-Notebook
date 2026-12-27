//! Key material, local endpoints and startup decisions for the Deve CLI and host.

// In the unit-test binary, route this crate's RNG calls through a scoped
// fixture. Only the two draws immediately following §A.5's "generating"
// checkpoint can be substituted. The library and age use their normal RNG.
#[cfg(all(test, feature = "owner", unix))]
extern crate getrandom as os_random;
#[cfg(all(test, feature = "owner", unix))]
extern crate self as getrandom;
#[cfg(all(test, feature = "owner", unix))]
use test_support::fixture_random as getrandom;

#[cfg(unix)]
#[path = "../../../crates/deve-local/src/acl.rs"]
mod acl;
#[cfg(unix)]
pub mod checkout;
#[cfg(unix)]
pub mod cli;
#[cfg(unix)]
pub mod device;
#[cfg(unix)]
pub mod drafts;
#[cfg(feature = "owner")]
pub mod drill;
#[cfg(unix)]
pub mod endpoint;
#[cfg(all(feature = "owner", unix))]
pub mod entries;
#[cfg(unix)]
pub mod host;
#[cfg(unix)]
pub mod identity_ipc;
#[cfg(unix)]
pub mod identity_store;
#[cfg(all(test, feature = "owner", unix))]
mod identity_tests;
#[cfg(all(feature = "owner", unix))]
pub mod init;
#[cfg(unix)]
pub mod journal;
#[cfg(unix)]
mod key_file;
#[path = "../../../crates/deve-local/src/launch/mod.rs"]
pub mod launch;
#[cfg(feature = "owner")]
pub mod paper_card;
#[cfg(all(feature = "owner", unix))]
pub mod root_file;
#[cfg(feature = "owner")]
pub mod root_payload;
#[cfg(all(feature = "owner", unix))]
pub mod root_signer;
#[cfg(unix)]
pub mod session;
#[cfg(unix)]
#[path = "../../../crates/deve-local/src/state/mod.rs"]
pub mod state;
#[cfg(feature = "testkit")]
pub mod steps;
#[cfg(all(test, unix))]
mod test_support;
#[cfg(unix)]
mod unlock;
