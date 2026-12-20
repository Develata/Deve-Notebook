//! Read raw frames after a real server-side capacity refusal.
#![cfg(unix)]
mod support;
use deve_model::{
    json::{Encode, Outgoing},
    wire::{ByteLimit, Error},
};
use futures_util::{SinkExt, StreamExt, future::join};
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
        let mut sent = 0;
        while sent < input.len() {
            match tx.write(&input[sent..]).await {
                Ok(0) | Err(_) => break,
                Ok(n) => sent += n,
            }
        }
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
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut input = Vec::new();
            frame(&mut input, true, true, MAX + 1);
            let mut fragments = Vec::new();
            frame(&mut fragments, true, false, MAX);
            frame(&mut fragments, false, true, 1);
            for (case, bytes) in [
                ("header", &input[..14]),
                ("body", &input[..]),
                ("fragments", &fragments[..]),
            ] {
                for drain in [false, true] {
                    tokio::time::timeout(Duration::from_secs(10), trial(case, bytes, drain))
                        .await
                        .unwrap();
                }
            }
        });
}
