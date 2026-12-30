//! The private channel between an application and `holochain-moq-conductor`, the helper program that
//! runs Holochain without an admin port.
//!
//! The channel has no address, so no other program can connect to it. On Unix it is an unnamed
//! socket pair: unlike a pipe, another process of the same user cannot open it through
//! `/proc/<pid>/fd`. On Windows it is the helper's standard input and output.
//!
//! Every message is a frame. The application first sends the passphrase and the helper answers with
//! a [`Started`]. Then each [`AdminRequest`] gets one [`AdminResponse`], in order. The helper exits
//! when the channel closes, so it cannot outlive the application, however that ends.

mod client;
mod platform;

pub use client::{ConductorError, ConductorProcess};
pub use holochain_conductor_api::{AdminRequest, AdminResponse};
pub use platform::inherited;

use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The helper's first message: running, or the reason why not.
pub type Started = Result<(), String>;

pub type Reader = Box<dyn AsyncRead + Send + Unpin>;
pub type Writer = Box<dyn AsyncWrite + Send + Unpin>;

/// Largest message that either side accepts.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Send one message: its length as four little-endian bytes, then its content.
pub async fn write_frame<W>(writer: &mut W, content: &[u8]) -> io::Result<()>
where
    W: AsyncWrite + Unpin + ?Sized,
{
    if content.len() > MAX_FRAME_BYTES {
        return Err(too_large(content.len()));
    }
    writer
        .write_all(&(content.len() as u32).to_le_bytes())
        .await?;
    writer.write_all(content).await?;
    writer.flush().await
}

/// Receive one message. `None` when the other side closed the channel between two messages.
pub async fn read_frame<R>(reader: &mut R) -> io::Result<Option<Vec<u8>>>
where
    R: AsyncRead + Unpin + ?Sized,
{
    let mut length = [0u8; 4];
    if reader.read(&mut length[..1]).await? == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut length[1..]).await?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(too_large(length));
    }
    let mut content = vec![0; length];
    reader.read_exact(&mut content).await?;
    Ok(Some(content))
}

fn too_large(length: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("a message of {length} bytes is over the limit of {MAX_FRAME_BYTES}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_arrive_whole_and_in_order() {
        let (mut a, mut b) = tokio::io::duplex(8);
        let sender = tokio::spawn(async move {
            for content in [&b"first, longer than the buffer"[..], b"", b"last"] {
                write_frame(&mut a, content).await.unwrap();
            }
        });
        assert_eq!(
            read_frame(&mut b).await.unwrap().unwrap(),
            b"first, longer than the buffer"
        );
        assert_eq!(read_frame(&mut b).await.unwrap().unwrap(), b"");
        assert_eq!(read_frame(&mut b).await.unwrap().unwrap(), b"last");
        assert_eq!(read_frame(&mut b).await.unwrap(), None, "closed");
        sender.await.unwrap();
    }

    #[tokio::test]
    async fn a_cut_off_frame_is_an_error() {
        let mut cut_length: &[u8] = &[4, 0];
        assert!(read_frame(&mut cut_length).await.is_err());
        let mut cut_content: &[u8] = &[4, 0, 0, 0, 1, 2];
        assert!(read_frame(&mut cut_content).await.is_err());
    }

    #[tokio::test]
    async fn an_oversized_frame_is_refused_before_it_is_read() {
        let length = (MAX_FRAME_BYTES as u32 + 1).to_le_bytes();
        let e = read_frame(&mut &length[..]).await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    }
}
