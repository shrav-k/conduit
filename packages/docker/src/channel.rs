//! The run's stdio as one byte stream over Docker's attach: stdout frames are read, stdin is
//! written, and stderr frames are dropped.
use bollard::{container::LogOutput, errors::Error};
use bytes::{Buf, Bytes};
use futures_util::Stream;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

type Output = Pin<Box<dyn Stream<Item = Result<LogOutput, Error>> + Send>>;
type Input = Pin<Box<dyn AsyncWrite + Send>>;

pub(crate) struct AttachChannel {
    output: Output,
    input: Input,
    pending: Bytes,
    ended: bool,
}

impl AttachChannel {
    pub(crate) fn new(output: Output, input: Input) -> Self {
        Self {
            output,
            input,
            pending: Bytes::new(),
            ended: false,
        }
    }
}

impl AsyncRead for AttachChannel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if !self.pending.is_empty() {
                let count = self.pending.len().min(buf.remaining());
                buf.put_slice(&self.pending[..count]);
                self.pending.advance(count);
                return Poll::Ready(Ok(()));
            }
            if self.ended {
                return Poll::Ready(Ok(()));
            }
            match self.output.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(LogOutput::StdOut { message }))) => self.pending = message,
                // Standard error is dropped; nothing else arrives on a stream without a terminal.
                Poll::Ready(Some(Ok(_))) => {}
                // Docker's own text is never passed on.
                Poll::Ready(Some(Err(_))) => {
                    self.ended = true;
                    return Poll::Ready(Err(io::Error::other("the attach stream failed")));
                }
                Poll::Ready(None) => self.ended = true,
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl AsyncWrite for AttachChannel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.input.as_mut().poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.input.as_mut().poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.input.as_mut().poll_shutdown(cx)
    }
}
