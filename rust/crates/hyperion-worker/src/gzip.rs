//! A small gzip writer for export objects.
//!
//! The workspace has no compression crate, and adding one is the owner's decision. This writer
//! emits a standards-compliant gzip member whose deflate stream uses stored (uncompressed) blocks:
//! any gzip reader decompresses it, but it saves no space. That is the deliberate trade: the format
//! and the checksum are correct, and a future compression dependency can replace the block writer
//! without changing the keys, the readers or the tests.

/// Header (10 bytes), then the deflate stream, then CRC-32 and ISIZE.
const HEADER: [u8; 10] = [0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];
/// One stored block carries at most this many bytes.
const BLOCK: usize = 65_535;

/// Compresses `data` as one gzip member.
#[must_use]
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / BLOCK * 5 + 18);
    out.extend_from_slice(&HEADER);
    if data.is_empty() {
        write_stored_block(&mut out, &[], true);
    } else {
        let mut chunks = data.chunks(BLOCK).peekable();
        while let Some(chunk) = chunks.next() {
            write_stored_block(&mut out, chunk, chunks.peek().is_none());
        }
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&isize(data).to_le_bytes());
    out
}

fn write_stored_block(out: &mut Vec<u8>, chunk: &[u8], is_final: bool) {
    let length = u16::try_from(chunk.len()).unwrap_or(u16::MAX);
    out.push(u8::from(is_final));
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&(!length).to_le_bytes());
    out.extend_from_slice(chunk);
}

/// The length modulo 2^32 that the gzip trailer stores.
fn isize(data: &[u8]) -> u32 {
    let low = data.len() & 0xffff_ffff;
    u32::try_from(low).unwrap_or(u32::MAX)
}

/// CRC-32/ISO-HDLC (the gzip polynomial), bitwise so no table needs indexing.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0_u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::gzip;

    #[test]
    fn crc32_matches_the_check_value_for_123456789() {
        // The standard CRC-32 check value.
        let mut data = Vec::new();
        data.extend_from_slice(&gzip(b"123456789"));
        let trailer = &data[data.len() - 8..];
        let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
        assert_eq!(crc, 0xcbf4_3926);
    }

    #[test]
    fn a_member_has_the_gzip_magic_and_the_input_size() {
        let data = b"hello\n";
        let member = gzip(data);
        assert_eq!(&member[..2], &[0x1f, 0x8b]);
        assert_eq!(&member[2..4], &[0x08, 0x00]);
        let trailer = &member[member.len() - 4..];
        assert_eq!(
            u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]),
            data.len() as u32
        );
    }
}
