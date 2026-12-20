use super::*;
use futures_util::{FutureExt, SinkExt, StreamExt};
use proptest::prelude::*;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::Role},
};

struct Feed<'a>(&'a [u8]);
impl AsyncRead for Feed<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.0.is_empty() {
            return Poll::Pending;
        }
        let n = buf.remaining().min(self.0.len());
        buf.put_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Poll::Ready(Ok(()))
    }
}

fn frame(out: &mut Vec<u8>, op: u8, n: usize, masked: bool) {
    out.push(op);
    let mask = if masked { 128 } else { 0 };
    match n {
        0..=125 => out.push(mask | n as u8),
        126..=65535 => {
            out.push(mask | 126);
            out.extend((n as u16).to_be_bytes());
        }
        _ => {
            out.push(mask | 127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    if masked {
        out.extend([0; 4]);
    }
    out.resize(out.len() + n, b'a');
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, failure_persistence: None, ..Default::default() })]
    #[test]
    fn frame_cuts(masked in any::<bool>(), cases in prop::collection::vec(
        (1u8..3, prop::collection::vec(0usize..500,1..6),0usize..126),1..12),
        cuts in prop::collection::vec(1usize..2048,1..64)) {
        let mut bytes = vec![];
        let mut boundaries = vec![];
        let mut controls = vec![];
        let mut data = vec![];
        for (op, sizes, n) in cases.into_iter().chain([(1,vec![65536,0],3)]) {
            frame(&mut bytes,0x8a,n,masked);
            boundaries.push(bytes.len());
            for (i,&size) in sizes.iter().enumerate() {
                let last = i+1==sizes.len();
                frame(&mut bytes,(if i==0 {op} else {0}) | if last {128} else {0}, size,masked);
                if !last {
                    frame(&mut bytes,0x89,n,masked);
                    controls.push(bytes.len());
                }
            }
            boundaries.push(bytes.len());
            data.push((bytes.len(),sizes.iter().sum::<usize>()));
        }
        let mut stream = Tracked::new(tokio::io::join(Feed(&[]),tokio::io::sink()),Duration::from_secs(1));
        stream.upgraded().unwrap();
        let mut ws = WebSocketStream::from_raw_socket(stream,if masked {Role::Server} else {Role::Client},None).now_or_never().unwrap();
        let mut offset=0;
        let mut seen=0;
        let mut ends=boundaries.clone();
        ends.extend(controls);
        ends.extend(cuts.into_iter().scan(0,|n,v| { *n+=v; Some((*n).min(bytes.len())) }));
        ends.sort_unstable();
        ends.dedup();
        for end in ends {
            ws.get_mut().io.reader_mut().0=&bytes[offset..end];
            while let Some(item)=ws.next().now_or_never() {
                match item.unwrap().unwrap() {
                    Message::Ping(_) => ws.flush().now_or_never().unwrap().unwrap(),
                    Message::Pong(_) => (),
                    msg => {prop_assert_eq!(msg.len(),data[seen].1); seen+=1;}
                }
            }
            prop_assert_eq!(seen,data.partition_point(|(p,_)| *p <= end));
            prop_assert_eq!(ws.get_ref().deadline.is_none(),boundaries.contains(&end));
            offset=end;
        }
    }
}

#[test]
fn clock_edges() {
    let t = Instant::now();
    let mut s = Tracked::new((), Duration::from_millis(100));
    let at = |n| t + Duration::from_millis(n);
    s.observe(b"HTTP/1.1 101\r\n\r\n\x01\x01a", t);
    s.observe(b"\x89\x00\x80", at(30));
    assert_eq!(s.deadline, Some(at(100)));
    s.reading(false, at(40));
    assert!(s.deadline.is_none());
    s.reading(true, at(500));
    assert_eq!(s.deadline, Some(at(560)));
    s.observe(b"\x00\x81\x01", at(520));
    assert_eq!(s.deadline, Some(at(620)));
    s.observe(b"a", at(600));
    assert!(s.deadline.is_none());
}
