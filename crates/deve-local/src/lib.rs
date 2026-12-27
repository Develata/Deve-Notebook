//! Local host discovery and startup shared by the CLI and desktop.

#[cfg(unix)]
pub mod acl;
#[cfg(unix)]
pub mod endpoint;
#[cfg(unix)]
pub mod key_file;
pub mod launch;
#[cfg(unix)]
pub mod state;
#[cfg(all(unix, any(test, feature = "testkit")))]
#[doc(hidden)]
pub mod test_support;
#[cfg(unix)]
mod unlock;
