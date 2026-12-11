//! The gzip writer for export objects: a `flate2` deflate stream (default level), handed out in
//! upload-sized parts.
//!
//! [`GzipWriter`] is incremental: an export feeds it one JSON line at a time and takes a full part
//! whenever the compressed output reaches the uploader's part size, so memory stays near one part
//! rather than one window. The encoder only ever appends to its buffer, so draining the front of it
//! between writes leaves one valid member when the parts are joined.
use std::io::{self, Write as _};

use flate2::Compression;
use flate2::write::GzEncoder;

/// An incremental gzip member. `write` compresses into the buffer; `take_part` hands out a full
/// upload part as soon as one is ready; `finish` flushes the stream and writes the trailer.
pub struct GzipWriter {
    encoder: GzEncoder<Vec<u8>>,
}

impl GzipWriter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            encoder: GzEncoder::new(Vec::new(), Compression::default()),
        }
    }

    /// Compresses `data` into the member.
    ///
    /// # Errors
    /// The encoder's error; writing into memory does not fail in practice.
    pub fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.encoder.write_all(data)
    }

    /// A full part when the compressed output has reached `part_size`, otherwise `None`. The
    /// caller drains this in a loop, so one large line cannot leave more than one part buffered.
    pub fn take_part(&mut self, part_size: usize) -> Option<Vec<u8>> {
        let out = self.encoder.get_mut();
        if part_size == 0 || out.len() < part_size {
            return None;
        }
        Some(out.drain(..part_size).collect())
    }

    /// Closes the member and returns what is left of it: the end of the deflate stream, the CRC
    /// and the input size.
    ///
    /// # Errors
    /// The encoder's error; writing into memory does not fail in practice.
    pub fn finish(self) -> io::Result<Vec<u8>> {
        self.encoder.finish()
    }
}

impl Default for GzipWriter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use std::io::Read as _;

    use flate2::read::GzDecoder;

    use super::GzipWriter;

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut writer = GzipWriter::new();
        writer.write(data).unwrap();
        writer.finish().unwrap()
    }

    fn gunzip(member: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        GzDecoder::new(member).read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn crc32_matches_the_check_value_for_123456789() {
        // The standard CRC-32 check value sits in the trailer.
        let member = gzip(b"123456789");
        let trailer = &member[member.len() - 8..];
        let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
        assert_eq!(crc, 0xcbf4_3926);
    }

    #[test]
    fn a_member_has_the_gzip_magic_and_the_input_size() {
        let data = b"hello\n";
        let member = gzip(data);
        assert_eq!(&member[..3], &[0x1f, 0x8b, 0x08]);
        let trailer = &member[member.len() - 4..];
        assert_eq!(
            u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]),
            data.len() as u32
        );
    }

    #[test]
    fn repetitive_json_lines_compress() {
        // Input: 10,000 copies of one trace line. Stored blocks would be larger than the input.
        let line = br#"{"traceId":"0af7651916cd43dd8448eb211c80319c","name":"chat","status":"ok"}"#;
        let mut data = Vec::new();
        for _ in 0..10_000 {
            data.extend_from_slice(line);
            data.push(b'\n');
        }
        let member = gzip(&data);
        assert!(
            member.len() * 20 < data.len(),
            "{} bytes compressed to {}",
            data.len(),
            member.len()
        );
        assert_eq!(gunzip(&member), data);
    }

    #[test]
    fn parts_join_into_one_member_that_decompresses_to_the_input() {
        // Input: 20,000 varied lines, so the deflate stream emits several 4 KiB parts before
        // `finish` (the encoder holds output back until it has a block).
        let lines: Vec<Vec<u8>> = (0..20_000_u32)
            .map(|n| {
                format!(
                    "{{\"n\":{n},\"h\":\"{:x}\"}}\n",
                    n.wrapping_mul(2_654_435_761)
                )
                .into_bytes()
            })
            .collect();
        let mut writer = GzipWriter::new();
        let mut parts = Vec::new();
        let mut count = 0;
        for line in &lines {
            writer.write(line).unwrap();
            while let Some(part) = writer.take_part(4096) {
                assert_eq!(part.len(), 4096);
                parts.extend_from_slice(&part);
                count += 1;
            }
        }
        parts.extend_from_slice(&writer.finish().unwrap());
        assert!(count >= 2, "only {count} full parts");
        assert_eq!(gunzip(&parts), lines.concat());
    }
}
