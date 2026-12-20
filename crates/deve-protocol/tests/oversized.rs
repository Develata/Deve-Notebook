//! Check the pinned codec in isolation and the server driver over Unix sockets.
#![cfg(unix)]
mod io_support;
mod support;
use deve_model::{
    json::{Encode, Outgoing},
    wire::{ByteLimit, Error},
};
use deve_protocol::server;
use futures_util::{SinkExt, StreamExt, future::join};
use serde_json::{Value, json};
use std::time::Duration;
use support::*;
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        self, Message,
        protocol::{CloseFrame, Role, frame::coding::CloseCode},
    },
};

async fn raw_frame(reader: &mut (impl io::AsyncRead + Unpin), opcode: u8) -> io::Result<Vec<u8>> {
    assert_eq!(reader.read_u8().await?, 0x80 | opcode);
    let len = match reader.read_u8().await? {
        126 => reader.read_u16().await? as usize,
        n @ 0..=125 => n as usize,
        other => panic!("unexpected length or mask {other}"),
    };
    let mut data = vec![0; len];
    reader.read_exact(&mut data).await?;
    Ok(data)
}

fn refusals() -> [(&'static str, Vec<u8>); 3] {
    let mut input = Vec::new();
    frame(&mut input, true, true, MAX + 1);
    let mut fragments = Vec::new();
    frame(&mut fragments, true, false, MAX);
    frame(&mut fragments, false, true, 1);
    [
        ("header", input[..14].to_vec()),
        ("body", input),
        ("fragments", fragments),
    ]
}

// Try the entire input before reading. The server can close mid-write.
async fn send_input(tx: &mut (impl io::AsyncWrite + Unpin), input: &[u8]) -> usize {
    let mut sent = 0;
    while sent < input.len() {
        match tx.write(&input[sent..]).await {
            Ok(0) | Err(_) => break,
            Ok(n) => sent += n,
        }
    }
    sent
}

async fn trial(case: &str, input: &[u8], drain: bool) {
    let (server, mut client) = UnixStream::pair().unwrap();
    let answer = Outgoing::Error(
        None,
        &Error::MessageTooLarge(ByteLimit { limit: MAX as u32 }),
    )
    .to_json();
    let serve = async {
        let mut ws =
            WebSocketStream::from_raw_socket(server, Role::Server, Some(config(16384))).await;
        assert!(matches!(
            ws.next().await,
            Some(Err(tungstenite::Error::Capacity(_)))
        ));
        ws.send(Message::text(answer.clone())).await.unwrap();
        ws.send(Message::Close(Some(CloseFrame {
            code: CloseCode::Size,
            reason: "MessageTooLarge".into(),
        })))
        .await
        .unwrap();
        if drain {
            // The message stream has ended. Drain only the underlying socket.
            io::copy(ws.get_mut(), &mut io::sink()).await.unwrap()
        } else {
            0
        }
    };
    let (mut rx, mut tx) = client.split();
    let peer = async {
        // Delay reading until the write completes or fails. In the no-drain
        // trial the server has already dropped the socket at this point.
        let sent = send_input(&mut tx, input).await;
        let result = async {
            let text = raw_frame(&mut rx, 1).await?;
            assert_eq!(text, answer.as_bytes());
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&text)
                    .unwrap()
                    .get("id"),
                Some(&serde_json::Value::Null)
            );
            assert_eq!(raw_frame(&mut rx, 8).await?, b"\x03\xf1MessageTooLarge");
            io::Result::Ok(())
        }
        .await;
        let _ = tx.shutdown().await;
        (sent, result)
    };
    let (drained, (sent, result)) = join(serve, peer).await;
    eprintln!(
        "{case} drain={drain} sent={sent}/{} drained={drained} read={result:?}",
        input.len()
    );
    if drain {
        assert_eq!(sent, input.len());
    }
    result.unwrap();
}

#[test]
fn error_then_close() {
    io_support::runtime().block_on(async {
        for (case, bytes) in refusals() {
            for drain in [false, true] {
                tokio::time::timeout(Duration::from_secs(10), trial(case, &bytes, drain))
                    .await
                    .unwrap();
            }
        }
    });
}

async fn driver_trial(case: &str, input: &[u8]) {
    let (socket, mut peer) = UnixStream::pair().unwrap();
    let admission = server::Admission::new(Default::default()).unwrap();
    let (host, _jobs) = io_support::host();
    let (_sender, inbox) = server::channel();
    let driver = server::serve(
        socket,
        admission.reserve().unwrap(),
        io_support::context(),
        host,
        inbox,
    );
    let client = async {
        peer.write_all(io_support::HTTP.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        while !response.ends_with(b"\r\n\r\n") {
            response.push(peer.read_u8().await.unwrap());
        }
        assert!(response.starts_with(b"HTTP/1.1 101 "));

        let sent = send_input(&mut peer, input).await;
        eprintln!("driver {case} sent={sent}/{}", input.len());
        if case == "body" {
            assert!(sent > 14);
        } else {
            assert_eq!(sent, input.len());
        }
        let text = raw_frame(&mut peer, 1).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&text).unwrap(),
            json!({
                "jsonrpc": "2.0", "id": null,
                "error": {
                    "code": -32000, "message": "MessageTooLarge",
                    "data": {"code": "MessageTooLarge", "detail": {"limit": MAX}}
                }
            }),
            "{case}"
        );
        let close = raw_frame(&mut peer, 8).await.unwrap();
        assert_eq!(u16::from_be_bytes([close[0], close[1]]), 1009, "{case}");
        assert_eq!(&close[2..], b"MessageTooLarge", "{case}");
    };
    let (result, ()) = join(driver, client).await;
    result.unwrap();
}

#[test]
fn driver_error_then_close() {
    io_support::runtime().block_on(async {
        for (case, bytes) in refusals() {
            tokio::time::timeout(Duration::from_secs(10), driver_trial(case, &bytes))
                .await
                .unwrap();
        }
    });
}
