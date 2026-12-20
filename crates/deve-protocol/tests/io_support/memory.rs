use super::{HELLO, HTTP, masked};
use deve_model::wire::MESSAGE_BYTES as M;
use tokio::io::{self, AsyncReadExt};

pub fn full(mut text: String) -> Vec<u8> {
    text.extend(std::iter::repeat_n(' ', M - text.len()));
    masked(129, text.as_bytes())
}
pub fn stream(data: &[u8]) -> impl io::AsyncRead + io::AsyncWrite + Unpin + '_ {
    // A separate read for HTTP, exactly as after a successful upgrade.
    io::join(HTTP.as_bytes().chain(data), io::sink())
}

pub fn worst_hello() -> Vec<u8> {
    // Same maximum empty-string list as deve-model/tests/memory.rs.
    // This decodes successfully, then fails the capability check.
    let count = (M - HELLO.len() + 1) / 3;
    full(HELLO.replace("[]", &format!("[{}\"\"]", "\"\",".repeat(count - 1))))
}
