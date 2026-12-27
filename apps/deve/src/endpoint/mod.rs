//! Publication and cleanup under the host lock.
mod socket;
use deve_local::endpoint::{CheckedDirectory, Refusal, SocketName};
pub(crate) use socket::publish_tracked;
pub use socket::remove_if_same;

/// Publish the listener, discarding the identity if no shutdown cleanup is needed.
pub fn publish(
    dir: &CheckedDirectory,
    name: &SocketName,
    before_unlink: impl FnOnce(),
) -> Result<std::os::unix::net::UnixListener, Refusal> {
    publish_tracked(dir, name, before_unlink).map(|(listener, _)| listener)
}
