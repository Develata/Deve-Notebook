use super::*;
use tokio::io::AsyncWriteExt;

/// A wait given up in the middle of a message stops that message's clock: the
/// time the caller is away is not the peer's.
#[test]
fn a_wait_given_up_mid_message_stops_its_clock() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(async {
            let limits = HostLimits::default();
            let (near, far) = tokio::io::duplex(4096);
            let server = accept_hdr_async_with_config(
                far,
                |_: &Request, mut res: Response| {
                    res.headers_mut().insert(PROTOCOL, NAME.parse().unwrap());
                    Ok(res)
                },
                None,
            );
            let (client, server) =
                futures_util::future::join(Socket::upgrade(near, &limits, false), server).await;
            let (mut client, mut server) = (client.unwrap(), server.unwrap());
            // An unmasked text frame of four bytes, in two halves.
            server
                .get_mut()
                .write_all(&[0x81, 4, b'h', b'a'])
                .await
                .unwrap();
            let stop = pin!(time::sleep(Duration::from_secs(1)));
            assert!(client.message_or(stop).await.unwrap().is_none());
            time::advance(ms(limits.wire.read_deadline_ms) * 2).await;
            server.get_mut().write_all(b"lf").await.unwrap();
            let text = client.message().await.expect("the rest is in time");
            assert_eq!(text.as_str(), "half");
        });
}
