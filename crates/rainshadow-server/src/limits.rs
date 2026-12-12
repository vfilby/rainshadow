//! Connection-level limits (SPEC §6.5). The request pools in `http` count requests being
//! handled; a connection that is idle, mid-handshake or slowly sending headers is not a
//! request yet, and each one still holds a file descriptor and its TLS state. This module
//! bounds how many exist at once.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use axum_server::accept::Accept;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Default for `--max-connections`: open connections, counting those still in the TLS
/// handshake, across both HTTP versions. Beyond it, new connections are closed at accept.
pub const DEFAULT_MAX_CONNECTIONS: usize = 1024;

/// An `axum_server` acceptor that admits at most `n` connections at a time. The permit is
/// held by the returned stream, so it is released when the connection closes, however the
/// connection ends. Sits inside the TLS acceptor so a handshake can't run without a permit.
#[derive(Clone)]
pub struct ConnectionLimit {
    permits: Arc<Semaphore>,
    refused: Arc<AtomicU64>,
}

impl ConnectionLimit {
    pub fn new(n: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(n.max(1))),
            refused: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Connections closed at accept because the limit was reached (for logs and tests).
    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }

    /// Permits still free.
    pub fn available(&self) -> usize {
        self.permits.available_permits()
    }
}

impl<I, S> Accept<I, S> for ConnectionLimit
where
    I: AsyncRead + AsyncWrite + Unpin,
{
    type Stream = Limited<I>;
    type Service = S;
    type Future = std::future::Ready<io::Result<(Self::Stream, Self::Service)>>;

    fn accept(&self, stream: I, service: S) -> Self::Future {
        let r = match self.permits.clone().try_acquire_owned() {
            Ok(permit) => Ok((
                Limited {
                    inner: stream,
                    _permit: permit,
                },
                service,
            )),
            Err(_) => {
                let n = self.refused.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_power_of_two() {
                    tracing::warn!(
                        refused = n,
                        "connection limit reached; closing new connections"
                    );
                }
                Err(io::Error::other("connection limit reached"))
            }
        };
        std::future::ready(r)
    }
}

/// A stream that holds one connection permit for as long as it lives.
pub struct Limited<I> {
    inner: I,
    _permit: OwnedSemaphorePermit,
}

impl<I: AsyncRead + Unpin> AsyncRead for Limited<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for Limited<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }
    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}
