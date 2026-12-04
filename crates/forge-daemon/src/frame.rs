//! NDJSON framing with a hard size limit.

use std::io;

use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FrameRead {
    /// A full line is in the buffer (without the newline).
    Frame,
    /// The stream ended before any byte.
    Eof,
    TooLarge,
}

/// Read one line into `buf` (cleared first), never buffering more than `max` bytes.
pub(crate) async fn read_frame<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<FrameRead> {
    buf.clear();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(if buf.is_empty() {
                FrameRead::Eof
            } else {
                FrameRead::Frame
            });
        }
        match available.iter().position(|b| *b == b'\n') {
            Some(at) => {
                if buf.len() + at > max {
                    reader.consume(at + 1);
                    return Ok(FrameRead::TooLarge);
                }
                buf.extend_from_slice(&available[..at]);
                reader.consume(at + 1);
                return Ok(FrameRead::Frame);
            }
            None => {
                let len = available.len();
                if buf.len() + len > max {
                    return Ok(FrameRead::TooLarge);
                }
                buf.extend_from_slice(available);
                reader.consume(len);
            }
        }
    }
}

pub(crate) async fn write_frame<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    msg: &T,
) -> io::Result<()> {
    let line = serde_json::to_vec(msg).map_err(io::Error::other)?;
    write_line(writer, line).await
}

/// Write one already-serialized NDJSON frame.
pub(crate) async fn write_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    mut line: Vec<u8>,
) -> io::Result<()> {
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn reads_lines_and_eof() {
        let mut reader = BufReader::new(&b"one\ntwo\n"[..]);
        let mut buf = Vec::new();
        assert_eq!(
            read_frame(&mut reader, &mut buf, 16).await.unwrap(),
            FrameRead::Frame
        );
        assert_eq!(buf, b"one");
        assert_eq!(
            read_frame(&mut reader, &mut buf, 16).await.unwrap(),
            FrameRead::Frame
        );
        assert_eq!(buf, b"two");
        assert_eq!(
            read_frame(&mut reader, &mut buf, 16).await.unwrap(),
            FrameRead::Eof
        );
    }

    #[tokio::test]
    async fn rejects_lines_over_the_limit() {
        let mut reader = BufReader::with_capacity(4, &b"0123456789\nok\n"[..]);
        let mut buf = Vec::new();
        assert_eq!(
            read_frame(&mut reader, &mut buf, 5).await.unwrap(),
            FrameRead::TooLarge
        );
    }

    #[tokio::test]
    async fn line_exactly_at_the_limit_is_accepted() {
        let mut reader = BufReader::new(&b"12345\n"[..]);
        let mut buf = Vec::new();
        assert_eq!(
            read_frame(&mut reader, &mut buf, 5).await.unwrap(),
            FrameRead::Frame
        );
    }
}
