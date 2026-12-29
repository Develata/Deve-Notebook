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

/// A whole message can come in one read with the start of the next: that
/// one's clock does not run while the caller is away either.
#[test]
fn the_next_message_s_clock_stops_when_one_is_returned() {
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
            // One whole unmasked text frame and half of a second.
            server
                .get_mut()
                .write_all(&[0x81, 2, b'o', b'n', 0x81, 4, b't', b'h'])
                .await
                .unwrap();
            assert_eq!(client.message().await.unwrap().as_str(), "on");
            time::advance(ms(limits.wire.read_deadline_ms) * 2).await;
            server.get_mut().write_all(b"en").await.unwrap();
            let text = client.message().await.expect("the rest is in time");
            assert_eq!(text.as_str(), "then");
        });
}

/// A read deadline that passes while the caller's `stop` is polled is found by
/// the pause that follows, not stored as nothing left.
#[test]
fn a_deadline_that_passes_in_the_stop_is_not_paused_away() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut limits = HostLimits::default();
            limits.wire.read_deadline_ms = 200;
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
            // One whole message and half of a second, whose clock now runs.
            server
                .get_mut()
                .write_all(&[0x81, 2, b'o', b'n', 0x81, 4, b't', b'h'])
                .await
                .unwrap();
            assert_eq!(client.message().await.unwrap().as_str(), "on");
            // The stop takes what is left of the deadline, then completes.
            let stop = pin!(std::future::poll_fn(|_| {
                std::thread::sleep(ms(limits.wire.read_deadline_ms) + ms(50));
                std::task::Poll::Ready(())
            }));
            let waited = client.message_or(stop).await;
            assert!(matches!(waited, Err(Error::Timeout("read"))), "{waited:?}");
        });
}

/// A read deadline that has passed when the caller's `stop` completes is still
/// the end of the connection.
#[test]
fn an_expired_deadline_is_not_hidden_by_the_stop() {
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
            // Half a message, whose deadline and the stop fall together.
            server
                .get_mut()
                .write_all(&[0x81, 4, b'h', b'a'])
                .await
                .unwrap();
            let stop = pin!(time::sleep(ms(limits.wire.read_deadline_ms)));
            let waited = client.message_or(stop).await;
            assert!(matches!(waited, Err(Error::Timeout("read"))), "{waited:?}");
        });
}

/// A stream whose next read comes back only after `late`.
struct Late<S> {
    io: S,
    late: std::sync::Arc<std::sync::Mutex<Option<Duration>>>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Late<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let read = Pin::new(&mut self.io).poll_read(cx, buf);
        if read.is_ready()
            && let Some(late) = self.late.lock().unwrap().take()
        {
            std::thread::sleep(late);
        }
        read
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for Late<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// The last bytes of a message that are read after its deadline do not end it
/// in time: the deadline is compared again with the time of the read.
#[test]
fn a_message_whose_last_read_ends_late_is_not_taken() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut limits = HostLimits::default();
            limits.wire.read_deadline_ms = 200;
            let (near, far) = tokio::io::duplex(4096);
            let late = std::sync::Arc::new(std::sync::Mutex::new(None));
            let near = Late {
                io: near,
                late: late.clone(),
            };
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
            server
                .get_mut()
                .write_all(&[0x81, 4, b'h', b'a'])
                .await
                .unwrap();
            let stop = pin!(time::sleep(Duration::from_millis(10)));
            assert!(client.message_or(stop).await.unwrap().is_none());
            server.get_mut().write_all(b"lf").await.unwrap();
            *late.lock().unwrap() = Some(ms(limits.wire.read_deadline_ms) + ms(50));
            let waited = client.message().await;
            assert!(matches!(waited, Err(Error::Timeout("read"))), "{waited:?}");
        });
}

/// A codec made anew speaks for the same end and loses nothing: a message half
/// here, a whole one behind the one that was returned, a pong not yet out.
#[test]
fn a_codec_made_anew_loses_nothing() {
    use std::future::poll_fn;
    async fn text(s: &mut Socket<tokio::io::DuplexStream>) -> String {
        s.message().await.unwrap().to_string()
    }
    async fn nothing(s: &mut Socket<tokio::io::DuplexStream>) {
        poll_fn(|cx| {
            assert!(s.read(cx).is_pending());
            Poll::Ready(())
        })
        .await
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(async {
            let limits = HostLimits::default();
            let (near, far) = tokio::io::duplex(4096);
            let (client, server) = futures_util::future::join(
                Socket::upgrade(near, &limits, false),
                Socket::upgrade(far, &limits, true),
            )
            .await;
            let (mut client, mut server) = (client.unwrap(), server.unwrap());
            for word in ["one", "two"] {
                nothing(&mut client).await;
                nothing(&mut server).await;
                assert!(client.empty && server.empty);
                client = client.rest().await;
                server = server.rest().await;
                client.text(word.into()).unwrap();
                client.drained().await.unwrap();
                assert_eq!(text(&mut server).await, word);
                server.text(word.into()).unwrap();
                server.drained().await.unwrap();
                assert_eq!(text(&mut client).await, word);
            }
            // Unmasked frames, as only a server sends them.
            let raw = server.ws.get_mut();
            raw.write_all(&[0x81, 4, b'h', b'a']).await.unwrap();
            nothing(&mut client).await;
            client = client.rest().await;
            let raw = server.ws.get_mut();
            raw.write_all(&[b'l', b'f', 0x81, 1, b'a', 0x81, 1, b'b'])
                .await
                .unwrap();
            for word in ["half", "a", "b"] {
                assert_eq!(text(&mut client).await, word);
                client = client.rest().await;
            }
            server.ws.get_mut().write_all(&[0x89, 0]).await.unwrap();
            poll_fn(|cx| {
                assert!(matches!(client.read(cx), Poll::Ready(Ok(Event::Control))));
                Poll::Ready(())
            })
            .await;
            client = client.rest().await;
            client.drained().await.unwrap();
            poll_fn(|cx| {
                assert!(matches!(server.read(cx), Poll::Ready(Ok(Event::Control))));
                Poll::Ready(())
            })
            .await;
        });
}
