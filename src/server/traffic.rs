use axum_server::accept::Accept;
use std::{
    future::{Ready, ready},
    io::{self, IoSlice},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

#[derive(Clone, Copy, Default)]
pub struct TrafficTotals {
    pub sent: u64,
    pub received: u64,
}

#[derive(Default)]
struct Counters {
    sent: AtomicU64,
    received: AtomicU64,
}

#[derive(Clone, Default)]
pub(super) struct Traffic(Arc<Counters>);

impl Traffic {
    pub(super) fn totals(&self) -> TrafficTotals {
        TrafficTotals {
            sent: self.0.sent.load(Relaxed),
            received: self.0.received.load(Relaxed),
        }
    }
}

impl<S> Accept<TcpStream, S> for Traffic {
    type Stream = TrafficStream;
    type Service = S;
    type Future = Ready<io::Result<(TrafficStream, S)>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        // Send short TLS and HTTP responses promptly, even with unacknowledged data.
        ready(stream.set_nodelay(true).map(|()| {
            (
                TrafficStream {
                    stream,
                    counters: self.0.clone(),
                },
                service,
            )
        }))
    }
}

pub(super) struct TrafficStream {
    stream: TcpStream,
    counters: Arc<Counters>,
}

impl AsyncRead for TrafficStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.stream).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = result {
            self.counters
                .received
                .fetch_add((buf.filled().len() - before) as u64, Relaxed);
        }
        result
    }
}

impl AsyncWrite for TrafficStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, buf);
        if let Poll::Ready(Ok(bytes)) = result {
            self.counters.sent.fetch_add(bytes as u64, Relaxed);
        }
        result
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(bytes)) = result {
            self.counters.sent.fetch_add(bytes as u64, Relaxed);
        }
        result
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[test]
    fn counts_reads_and_both_write_methods() -> io::Result<()> {
        tokio::runtime::Runtime::new()?.block_on(async {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
            let mut client = TcpStream::connect(listener.local_addr()?).await?;
            let (stream, _) = listener.accept().await?;
            let traffic = Traffic::default();
            let (mut server, ()) = traffic.accept(stream, ()).await?;
            assert!(server.stream.nodelay()?);

            client.write_all(b"upload").await?;
            server.read_exact(&mut [0; 6]).await?;
            assert_eq!(traffic.totals().received, 6);
            assert_eq!(traffic.totals().sent, 0);

            server.write_all(b"ok").await?;
            let sent = server
                .write_vectored(&[IoSlice::new(b"more"), IoSlice::new(b"data")])
                .await?;
            client.read_exact(&mut vec![0; 2 + sent]).await?;
            assert_eq!(traffic.totals().sent, (2 + sent) as u64);
            assert_eq!(traffic.totals().received, 6);
            Ok(())
        })
    }
}
