use std::io;

use prost::Message;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use wireloom_proto::{WIRE_MAX_FRAME_BYTES, wire::v1::WireFrame};

const REUSE_BUF_SHRINK_THRESHOLD: usize = 64 * 1024;

pub async fn write_wire_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &WireFrame,
) -> io::Result<()> {
    let mut scratch = Vec::with_capacity(4 + frame.encoded_len());
    write_wire_frame_with_buf(writer, frame, &mut scratch).await
}

/// Encodes and writes a length-prefixed `WireFrame` reusing `scratch` across calls
/// (single `write_all` syscall, zero per-frame heap allocation in steady state).
pub async fn write_wire_frame_with_buf<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &WireFrame,
    scratch: &mut Vec<u8>,
) -> io::Result<()> {
    let payload_len = frame.encoded_len();
    if payload_len > WIRE_MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("wire frame too large: {} bytes", payload_len),
        ));
    }
    scratch.clear();
    scratch.reserve(4 + payload_len);
    scratch.extend_from_slice(&(payload_len as u32).to_le_bytes());
    frame
        .encode(scratch)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    writer.write_all(scratch).await?;
    writer.flush().await?;
    if scratch.capacity() > REUSE_BUF_SHRINK_THRESHOLD {
        scratch.clear();
        scratch.shrink_to(REUSE_BUF_SHRINK_THRESHOLD);
    }
    Ok(())
}

pub async fn read_wire_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> io::Result<Option<WireFrame>> {
    let mut scratch = Vec::new();
    read_wire_frame_with_buf(reader, &mut scratch).await
}

/// Reads and decodes a length-prefixed `WireFrame` reusing `scratch` across frames.
pub async fn read_wire_frame_with_buf<R: AsyncRead + Unpin>(
    reader: &mut R,
    scratch: &mut Vec<u8>,
) -> io::Result<Option<WireFrame>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > WIRE_MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid wire frame length: {len}"),
        ));
    }
    scratch.resize(len, 0);
    reader.read_exact(scratch).await?;
    let frame = WireFrame::decode(scratch.as_slice())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if scratch.capacity() > REUSE_BUF_SHRINK_THRESHOLD {
        scratch.clear();
        scratch.shrink_to(REUSE_BUF_SHRINK_THRESHOLD);
    }
    Ok(Some(frame))
}
