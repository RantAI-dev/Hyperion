//! AWS Signature Version 4: canonical request, string to sign and signing key.
//!
//! The signer is deliberately independent of the HTTP call so the published AWS test vectors can be
//! asserted against it, and so a caller can inspect the canonical request when a provider refuses a
//! signature. Nothing here logs a credential.

use sha2::{Digest, Sha256};

use crate::hmac::hmac_sha256;

/// One request to sign: the pieces the canonical request is made of.
pub struct SignRequest<'a> {
    pub method: &'a str,
    /// Already URI-encoded, with `/` between segments.
    pub canonical_uri: &'a str,
    pub query: &'a [(String, String)],
    /// The headers to sign: lower-case names, sorted or not (this sorts a copy).
    pub headers: &'a [(String, String)],
    pub payload: &'a [u8],
    /// `YYYYMMDDTHHMMSSZ`, the value of `x-amz-date`.
    pub amz_date: &'a str,
    /// `YYYYMMDD`, the first scope segment.
    pub date_stamp: &'a str,
}

/// Everything a caller needs to put the request on the wire and to explain a refusal.
pub struct SignedHeaders {
    pub amz_date: String,
    pub content_sha256: String,
    pub authorization: String,
    pub canonical_request: String,
    pub string_to_sign: String,
    pub signature: String,
}

/// Signs `request` with `access_key_id` / `secret_access_key` for `region` and `service`.
#[must_use]
pub fn sign(
    access_key_id: &str,
    secret_access_key: &str,
    region: &str,
    service: &str,
    request: &SignRequest<'_>,
) -> SignedHeaders {
    let amz_date = request.amz_date;
    let date_stamp = request.date_stamp;
    let content_sha256 = hex::encode(Sha256::digest(request.payload));
    let (canonical_headers, signed_headers) = canonical_headers(request.headers);
    let canonical_query = canonical_query(request.query);
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        request.method,
        request.canonical_uri,
        canonical_query,
        canonical_headers,
        signed_headers,
        content_sha256
    );
    let scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let request_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{request_hash}");
    let key = signing_key(secret_access_key, date_stamp, region, service);
    let signature = hex::encode(hmac_sha256(&key, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    SignedHeaders {
        amz_date: amz_date.to_owned(),
        content_sha256,
        authorization,
        canonical_request,
        string_to_sign,
        signature,
    }
}

/// The signing key for one day: `HMAC(HMAC(HMAC(HMAC("AWS4"+secret, date), region), service),
/// "aws4_request")`.
#[must_use]
pub fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> [u8; 32] {
    let k_secret = format!("AWS4{secret}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

/// Sorted canonical headers and the semicolon-joined names, as SigV4 defines them.
fn canonical_headers(headers: &[(String, String)]) -> (String, String) {
    let mut sorted: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), collapse_spaces(value)))
        .collect();
    sorted.sort_by(|left, right| left.0.cmp(&right.0));
    let mut canonical = String::new();
    let mut names = Vec::with_capacity(sorted.len());
    for (name, value) in &sorted {
        canonical.push_str(name);
        canonical.push(':');
        canonical.push_str(value);
        canonical.push('\n');
        names.push(name.clone());
    }
    (canonical, names.join(";"))
}

/// SigV4 trims outer spaces and collapses internal runs to one space in a header value.
fn collapse_spaces(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Sorted, URI-encoded query pairs. An empty value becomes `name=`.
#[must_use]
pub fn canonical_query(query: &[(String, String)]) -> String {
    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(name, value)| (encode_query(name), encode_query(value)))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// URI-encodes a path, preserving `/` between segments.
#[must_use]
pub fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// URI-encodes one query name or value; `/` is encoded here because it is not part of a query name.
#[must_use]
pub fn encode_query(value: &str) -> String {
    encode_segment(value)
}

/// RFC 3986 unreserved characters are left alone; everything else is `%XX` upper-case.
fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
    const ACCESS: &str = "AKIDEXAMPLE";

    #[test]
    fn signing_key_matches_the_aws_example() {
        let key = signing_key(SECRET, "20120215", "us-east-1", "iam");
        assert_eq!(
            hex::encode(key),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );
    }

    #[test]
    fn get_vanilla_matches_the_aws_test_suite_vector() {
        let headers = [
            ("host".to_owned(), "example.amazonaws.com".to_owned()),
            ("x-amz-date".to_owned(), "20150830T123600Z".to_owned()),
        ];
        let signed = sign(
            ACCESS,
            SECRET,
            "us-east-1",
            "service",
            &SignRequest {
                method: "GET",
                canonical_uri: "/",
                query: &[],
                headers: &headers,
                payload: b"",
                amz_date: "20150830T123600Z",
                date_stamp: "20150830",
            },
        );
        assert_eq!(
            signed.canonical_request,
            "GET\n/\n\nhost:example.amazonaws.com\nx-amz-date:20150830T123600Z\n\nhost;x-amz-date\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            signed.signature,
            "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
        assert!(
            signed
                .authorization
                .starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=")
        );
    }

    #[test]
    fn query_pairs_are_sorted_and_encoded() {
        let query = [
            ("uploadId".to_owned(), "a+b/c=".to_owned()),
            ("partNumber".to_owned(), "2".to_owned()),
        ];
        assert_eq!(
            canonical_query(&query),
            "partNumber=2&uploadId=a%2Bb%2Fc%3D"
        );
        assert_eq!(encode_path("/a b/c"), "/a%20b/c");
    }
}
