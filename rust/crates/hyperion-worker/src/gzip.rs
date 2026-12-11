//! A small gzip writer for export objects.
//!
//! The workspace has no compression crate, and adding one is the owner's decision. This writer
//! emits a standards-compliant gzip member whose deflate stream uses stored (uncompressed) blocks:
//! any gzip reader decompresses it, but it saves no space. That is the deliberate trade: the format
//! and the checksum are correct, and a future compression dependency can replace the block writer
//! without changing the keys, the readers or the tests.
//!
//! [`GzipWriter`] is incremental: an export feeds it one JSON line at a time and takes a full part
//! whenever the output reaches the uploader's part size, so memory stays near one part rather than
//! one window.

/// Header (10 bytes), then the deflate stream, then CRC-32 and ISIZE.
const HEADER: [u8; 10] = [0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];
/// One stored block carries at most this many bytes.
const BLOCK: usize = 65_535;

/// The CRC-32 table for the gzip polynomial, built once at compile time.
#[allow(
    clippy::indexing_slicing,
    reason = "the loop is bounded by the table's own length"
)]
const fn crc_table() -> [u32; 256] {
    let mut table = [0_u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 0 {
                value >> 1
            } else {
                0xedb8_8320 ^ (value >> 1)
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

/// An incremental gzip member. `write` appends stored blocks; `take_part` hands out a full upload
/// part as soon as one is ready; `finish` writes the final block and trailer.
pub struct GzipWriter {
    out: Vec<u8>,
    crc: u32,
    size: u32,
}

impl GzipWriter {
    #[must_use]
    pub fn new() -> Self {
        let mut out = Vec::with_capacity(HEADER.len() + 5 + 8);
        out.extend_from_slice(&HEADER);
        Self {
            out,
            crc: 0xffff_ffff,
            size: 0,
        }
    }

    /// Appends `data` as one or more stored blocks. The block header is written by this call, but
    /// no bytes are ever split across calls incorrectly: the next call starts a new block.
    pub fn write(&mut self, data: &[u8]) {
        for chunk in data.chunks(BLOCK) {
            write_stored_block(&mut self.out, chunk, false);
        }
        self.crc = crc32_update(self.crc, data);
        self.size = self
            .size
            .wrapping_add(u32::try_from(data.len() & 0xffff_ffff).unwrap_or(u32::MAX));
    }

    /// A full part when the output has reached `part_size`, otherwise `None`. The caller drains
    /// this in a loop, so one large line cannot leave more than one part buffered.
    pub fn take_part(&mut self, part_size: usize) -> Option<Vec<u8>> {
        if part_size == 0 || self.out.len() < part_size {
            return None;
        }
        Some(self.out.drain(..part_size).collect())
    }

    /// Closes the member: one final empty stored block, the CRC and the input size.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        write_stored_block(&mut self.out, &[], true);
        self.out.extend_from_slice(&(!self.crc).to_le_bytes());
        self.out.extend_from_slice(&self.size.to_le_bytes());
        self.out
    }
}

impl Default for GzipWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// Compresses all of `data` as one member. The export uses [`GzipWriter`] directly.
#[must_use]
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut writer = GzipWriter::new();
    writer.write(data);
    writer.finish()
}

fn write_stored_block(out: &mut Vec<u8>, chunk: &[u8], is_final: bool) {
    let length = u16::try_from(chunk.len()).unwrap_or(u16::MAX);
    out.push(u8::from(is_final));
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&(!length).to_le_bytes());
    out.extend_from_slice(chunk);
}

/// CRC-32/ISO-HDLC over `data`, continuing from `crc` (which starts at `0xffff_ffff`).
fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut crc = crc;
    for &byte in data {
        let index = ((crc ^ u32::from(byte)) & 0xff) as usize;
        let entry = CRC_TABLE.get(index).copied().unwrap_or(0);
        crc = entry ^ (crc >> 8);
    }
    crc
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::{GzipWriter, gzip};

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

    #[test]
    fn parts_are_the_same_member_as_finishing_in_one_go() {
        let mut writer = GzipWriter::new();
        writer.write(b"one\n");
        writer.write(b"two\n");
        writer.write(b"three\n");
        let whole = writer.finish();

        let mut writer = GzipWriter::new();
        let mut parts = Vec::new();
        for line in [b"one\n".as_slice(), b"two\n", b"three\n"] {
            writer.write(line);
            while let Some(part) = writer.take_part(3) {
                parts.extend_from_slice(&part);
            }
        }
        parts.extend_from_slice(&writer.finish());
        assert_eq!(parts, whole);
    }
}
