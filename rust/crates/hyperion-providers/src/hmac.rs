//! HMAC-SHA256 (RFC 2104), the one primitive the webhook signature and AWS Signature Version 4
//! share. `sha2` supplies the hash; the block size below is SHA-256's 64 bytes.

use sha2::{Digest, Sha256};

/// HMAC-SHA256 of `message` under `key`.
#[must_use]
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut key_block = [0_u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        if let Some(head) = key_block.get_mut(..digest.len()) {
            head.copy_from_slice(&digest);
        }
    } else if let Some(head) = key_block.get_mut(..key.len()) {
        head.copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let inner_key: Vec<u8> = key_block.iter().map(|byte| byte ^ 0x36).collect();
    inner.update(&inner_key);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    let outer_key: Vec<u8> = key_block.iter().map(|byte| byte ^ 0x5c).collect();
    outer.update(&outer_key);
    outer.update(inner_digest);
    outer.finalize().into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::hmac_sha256;

    #[test]
    fn hmac_matches_the_rfc_4231_example() {
        // RFC 4231 test case 2.
        let digest = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(digest),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
