//! S3-compatible object storage: the few calls trace export needs, signed with AWS Signature
//! Version 4.
//!
//! The client does not retry. The worker's job queue owns retries and backoff; a second retry layer
//! would multiply attempts and ignore the queue's lease. The client also never logs a body: an S3
//! error body can quote the access key id.

pub mod sigv4;

use std::fmt;
use std::time::Duration;

use reqwest::Method;
use reqwest::header::HeaderMap;
use sha2::{Digest, Sha256};

use sigv4::{SignRequest, SignedHeaders};

/// The smallest part S3 accepts, and the largest object a single PUT may carry in this client.
pub const MIN_PART_SIZE: usize = 5 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);

/// An access key and secret, never printed.
#[derive(Clone)]
pub struct Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Credentials(<redacted>)")
    }
}

impl Credentials {
    #[must_use]
    pub fn new(access_key_id: impl Into<String>, secret_access_key: impl Into<String>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
        }
    }
}

/// Where and how to write. `prefix` is joined in front of every key this client writes.
#[derive(Clone)]
pub struct S3Config {
    /// Scheme, host and optional port only, such as `https://s3.us-east-1.amazonaws.com`.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    /// `true` writes `endpoint/bucket/key`; `false` writes `bucket.endpoint/key`.
    pub path_style: bool,
    pub credentials: Credentials,
}

impl fmt::Debug for S3Config {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("path_style", &self.path_style)
            .field("credentials", &self.credentials)
            .finish()
    }
}

/// Why a storage call failed. `Status` carries the provider's short error code, never its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum S3Error {
    Config(String),
    Network(String),
    Timeout,
    Status { status: u16, code: Option<String> },
}

impl fmt::Display for S3Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(message) => write!(formatter, "{message}"),
            Self::Network(message) => write!(
                formatter,
                "the storage provider could not be reached: {message}"
            ),
            Self::Timeout => formatter.write_str("the storage provider did not answer in time"),
            Self::Status { status, code } => match code {
                Some(code) => write!(formatter, "the storage provider answered {status} ({code})"),
                None => write!(formatter, "the storage provider answered {status}"),
            },
        }
    }
}

impl std::error::Error for S3Error {}

/// A signed S3 client over an already-egress-checked `reqwest::Client`.
#[derive(Clone)]
pub struct S3Client {
    client: reqwest::Client,
    config: S3Config,
}

impl S3Client {
    #[must_use]
    pub fn new(client: reqwest::Client, config: S3Config) -> Self {
        Self { client, config }
    }

    #[must_use]
    pub fn config(&self) -> &S3Config {
        &self.config
    }

    /// Writes one object with a single PUT.
    ///
    /// # Errors
    /// [`S3Error`] when the request cannot be built or the provider refuses it.
    pub async fn put_object(
        &self,
        key: &str,
        body: &[u8],
        content_type: &str,
    ) -> Result<u16, S3Error> {
        let (status, _, _) = self
            .send("PUT", key, &[], body.to_vec(), Some(content_type))
            .await?;
        Ok(status)
    }

    /// Deletes one object. S3's delete is idempotent; a 404 is still a provider error here so the
    /// test endpoint reports the truth.
    ///
    /// # Errors
    /// [`S3Error`] when the request cannot be built or the provider refuses it.
    pub async fn delete_object(&self, key: &str) -> Result<u16, S3Error> {
        let (status, _, _) = self.send("DELETE", key, &[], Vec::new(), None).await?;
        Ok(status)
    }

    /// Writes an object, switching to multipart above [`MIN_PART_SIZE`].
    ///
    /// # Errors
    /// [`S3Error`] when any part of the write fails. A started multipart upload is aborted on a
    /// failure so it does not linger in the bucket.
    pub async fn put_object_auto(
        &self,
        key: &str,
        body: &[u8],
        content_type: &str,
    ) -> Result<u16, S3Error> {
        self.put_object_with_part_size(key, body, content_type, MIN_PART_SIZE)
            .await
    }

    /// The same, with the part size the caller chooses. The test uses a small part size.
    ///
    /// # Errors
    /// [`S3Error`] when the part size is zero, a request fails, or the provider refuses a part.
    pub async fn put_object_with_part_size(
        &self,
        key: &str,
        body: &[u8],
        content_type: &str,
        part_size: usize,
    ) -> Result<u16, S3Error> {
        if part_size == 0 {
            return Err(S3Error::Config(
                "a multipart part cannot be empty".to_owned(),
            ));
        }
        if body.len() <= part_size {
            return self.put_object(key, body, content_type).await;
        }
        self.multipart(key, body, part_size).await
    }

    async fn multipart(&self, key: &str, body: &[u8], part_size: usize) -> Result<u16, S3Error> {
        let upload_id = self.begin_multipart(key).await?;
        let mut parts: Vec<(usize, String)> = Vec::new();
        for (index, chunk) in body.chunks(part_size).enumerate() {
            let number = index.saturating_add(1);
            match self.upload_part(key, &upload_id, number, chunk).await {
                Ok(etag) => parts.push((number, etag)),
                Err(error) => {
                    self.abort_after_failure(key, &upload_id).await;
                    return Err(error);
                }
            }
        }
        match self.complete_multipart(key, &upload_id, &parts).await {
            Ok(status) => Ok(status),
            Err(error) => {
                self.abort_after_failure(key, &upload_id).await;
                Err(error)
            }
        }
    }

    /// Starts a multipart upload and returns its id. The caller owns the parts from here on and
    /// must complete or abort it.
    ///
    /// # Errors
    /// [`S3Error`] when the provider refuses to start the upload or omits the id.
    pub async fn begin_multipart(&self, key: &str) -> Result<String, S3Error> {
        let query = vec![("uploads".to_owned(), String::new())];
        let (_, _, body) = self.send("POST", key, &query, Vec::new(), None).await?;
        element(&body, "UploadId")
            .ok_or_else(|| S3Error::Config("the provider did not return an upload id".to_owned()))
    }

    /// Uploads one part and returns its ETag with the surrounding quotes removed.
    ///
    /// # Errors
    /// [`S3Error`] when the provider refuses the part or returns no ETag.
    pub async fn upload_part(
        &self,
        key: &str,
        upload_id: &str,
        number: usize,
        body: &[u8],
    ) -> Result<String, S3Error> {
        let query = vec![
            ("partNumber".to_owned(), number.to_string()),
            ("uploadId".to_owned(), upload_id.to_owned()),
        ];
        let (status, headers, _) = self
            .send(
                "PUT",
                key,
                &query,
                body.to_vec(),
                Some("application/octet-stream"),
            )
            .await?;
        headers
            .get("etag")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.trim_matches('"').to_owned())
            .ok_or(S3Error::Status {
                status,
                code: Some("MissingETag".to_owned()),
            })
    }

    /// Completes a multipart upload. A provider that answers 200 with an `<Error>` body is still a
    /// failure.
    ///
    /// # Errors
    /// [`S3Error`] when the provider refuses the completion.
    pub async fn complete_multipart(
        &self,
        key: &str,
        upload_id: &str,
        parts: &[(usize, String)],
    ) -> Result<u16, S3Error> {
        let xml = complete_xml(parts);
        let query = vec![("uploadId".to_owned(), upload_id.to_owned())];
        let (status, _, body) = self
            .send(
                "POST",
                key,
                &query,
                xml.into_bytes(),
                Some("application/xml"),
            )
            .await?;
        if element(&body, "Error").is_some() {
            return Err(S3Error::Status {
                status,
                code: element(&body, "Code"),
            });
        }
        Ok(status)
    }

    /// Aborts a multipart upload. The caller sees a failure so it can log it with its own context
    /// (the destination, key and upload id) rather than swallowing it.
    ///
    /// # Errors
    /// [`S3Error`] when the provider refuses the abort.
    pub async fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<(), S3Error> {
        let query = vec![("uploadId".to_owned(), upload_id.to_owned())];
        self.send("DELETE", key, &query, Vec::new(), None).await?;
        Ok(())
    }

    /// Best-effort abort for the provider-level helper: a failed abort is logged, never hidden.
    async fn abort_after_failure(&self, key: &str, upload_id: &str) {
        if let Err(error) = self.abort_multipart(key, upload_id).await {
            tracing::warn!(
                bucket = %self.config.bucket,
                key = %key,
                upload_id = %upload_id,
                error = %error,
                "could not abort an incomplete multipart upload"
            );
        }
    }

    /// Signs and sends one request. The URL and the signed host are built from the same values.
    async fn send(
        &self,
        method: &str,
        key: &str,
        query: &[(String, String)],
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<(u16, HeaderMap, Vec<u8>), S3Error> {
        let (url, host, canonical_uri) = self.target(key, query)?;
        let http_method = Method::from_bytes(method.as_bytes())
            .map_err(|_| S3Error::Config("the storage method is not valid".to_owned()))?;
        let content_sha256 = hex::encode(Sha256::digest(&body));
        let (amz_date, date_stamp) = utc_stamps(unix_seconds());
        let headers = vec![
            ("host".to_owned(), host.clone()),
            ("x-amz-content-sha256".to_owned(), content_sha256.clone()),
            ("x-amz-date".to_owned(), amz_date.clone()),
        ];
        let signed: SignedHeaders = sigv4::sign(
            &self.config.credentials.access_key_id,
            &self.config.credentials.secret_access_key,
            &self.config.region,
            "s3",
            &SignRequest {
                method,
                canonical_uri: &canonical_uri,
                query,
                headers: &headers,
                payload: &body,
                amz_date: &amz_date,
                date_stamp: &date_stamp,
            },
        );
        let mut request = self
            .client
            .request(http_method, &url)
            .version(reqwest::Version::HTTP_11)
            .header("host", host)
            .header("x-amz-content-sha256", content_sha256)
            .header("x-amz-date", signed.amz_date.clone())
            .header("authorization", signed.authorization)
            .timeout(TIMEOUT)
            .body(body);
        if let Some(content_type) = content_type {
            request = request.header("content-type", content_type);
        }
        let response = request.send().await.map_err(network)?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response.bytes().await.map_err(network)?.to_vec();
        if !(200..300).contains(&status) {
            return Err(S3Error::Status {
                status,
                code: element(&body, "Code"),
            });
        }
        Ok((status, headers, body))
    }

    /// The URL to call, the `Host` value to sign, and the canonical URI that goes with them.
    fn target(
        &self,
        key: &str,
        query: &[(String, String)],
    ) -> Result<(String, String, String), S3Error> {
        let parsed = reqwest::Url::parse(&self.config.endpoint)
            .map_err(|_| S3Error::Config("the endpoint is not a URL".to_owned()))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(S3Error::Config(
                "the endpoint must use http or https".to_owned(),
            ));
        }
        if parsed.path() != "/" && !parsed.path().is_empty() {
            return Err(S3Error::Config(
                "the endpoint must not include a path".to_owned(),
            ));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| S3Error::Config("the endpoint has no host".to_owned()))?;
        let authority = match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let key = self.object_key(key);
        let encoded = sigv4::encode_path(&key);
        let (url_authority, canonical_uri) = if self.config.path_style {
            (
                authority,
                format!("/{}/{}", sigv4::encode_path(&self.config.bucket), encoded),
            )
        } else {
            if host.parse::<std::net::IpAddr>().is_ok() {
                return Err(S3Error::Config("an IP endpoint needs pathStyle".to_owned()));
            }
            (
                format!("{}.{}", self.config.bucket, authority),
                format!("/{encoded}"),
            )
        };
        let canonical_query = sigv4::canonical_query(query);
        let url = if canonical_query.is_empty() {
            format!("{}://{}{}", parsed.scheme(), url_authority, canonical_uri)
        } else {
            format!(
                "{}://{}{}?{}",
                parsed.scheme(),
                url_authority,
                canonical_uri,
                canonical_query
            )
        };
        Ok((url, url_authority, canonical_uri))
    }

    /// `prefix/key`, with no doubled separator.
    fn object_key(&self, key: &str) -> String {
        let prefix = self.config.prefix.trim_matches('/');
        let key = key.trim_start_matches('/');
        if prefix.is_empty() {
            key.to_owned()
        } else {
            format!("{prefix}/{key}")
        }
    }
}

/// Seconds since the Unix epoch; `0` when the clock is before it, which cannot sign a valid
/// request but also cannot panic.
fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// `(YYYYMMDDTHHMMSSZ, YYYYMMDD)` in UTC, without a date library.
fn utc_stamps(seconds: i64) -> (String, String) {
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    let hour = of_day / 3_600;
    let minute = of_day % 3_600 / 60;
    let second = of_day % 60;
    let (year, month, day) = civil_from_days(days);
    (
        format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z"),
        format!("{year:04}{month:02}{day:02}"),
    )
}

/// Howard Hinnant's `civil_from_days`: the calendar date for a day count from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

/// The endpoint rules an S3-compatible service accepts, shared by the API's save path and the
/// client. Returns the normalised `scheme://host[:port]` or the sentence a field error shows.
///
/// # Errors
/// The returned `&'static str` is the message for `400 invalid_request` at `/endpoint`.
pub fn normalize_endpoint(endpoint: &str, allow_private: bool) -> Result<String, &'static str> {
    if endpoint.is_empty() || endpoint.len() > 512 {
        return Err("Use an http:// or https:// endpoint of at most 512 characters.");
    }
    let parsed =
        reqwest::Url::parse(endpoint).map_err(|_| "Use an http:// or https:// endpoint.")?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Use an http:// or https:// endpoint.");
    }
    if parsed.scheme() == "http" && !allow_private {
        return Err(
            "Use an https:// endpoint. An http:// endpoint needs HYPERION_ALLOW_PRIVATE_NETWORKS=true.",
        );
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || (parsed.path() != "/" && !parsed.path().is_empty())
    {
        return Err("Use a scheme and host only, without a path, query, fragment or credentials.");
    }
    let host = parsed.host_str().ok_or("Use an endpoint with a host.")?;
    let policy = crate::http_client::EgressPolicy {
        allow_private_networks: allow_private,
        ..crate::http_client::EgressPolicy::default()
    };
    policy.check_url(endpoint).map_err(
        |_| "This address is private or is a cloud metadata address. Use a public address.",
    )?;
    Ok(match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    })
}

fn network(error: reqwest::Error) -> S3Error {
    if error.is_timeout() {
        S3Error::Timeout
    } else {
        // The reqwest text names the address but not the credential; still keep it one line.
        S3Error::Network(error.to_string())
    }
}

/// The text of the first `<name>…</name>` element, for the few XML bodies S3 sends.
fn element(body: &[u8], name: &str) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = text.find(&open)? + open.len();
    let rest = text.get(start..)?;
    let end = rest.find(&close)?;
    let value = rest.get(..end)?;
    Some(sanitize(value))
}

/// A provider error code is a short identifier; anything else is dropped.
fn sanitize(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .take(64)
        .collect()
}

/// The XML body that completes a multipart upload.
fn complete_xml(parts: &[(usize, String)]) -> String {
    let mut xml = String::from("<CompleteMultipartUpload>");
    for (number, etag) in parts {
        xml.push_str(&format!(
            "<Part><PartNumber>{number}</PartNumber><ETag>\"{}\"</ETag></Part>",
            escape(etag)
        ));
    }
    xml.push_str("</CompleteMultipartUpload>");
    xml
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::{Credentials, S3Client, S3Config, normalize_endpoint, utc_stamps};

    #[test]
    fn utc_stamps_match_known_epochs() {
        assert_eq!(
            utc_stamps(0),
            ("19700101T000000Z".to_owned(), "19700101".to_owned())
        );
        assert_eq!(
            utc_stamps(86_400),
            ("19700102T000000Z".to_owned(), "19700102".to_owned())
        );
        assert_eq!(
            utc_stamps(1_700_000_000),
            ("20231114T221320Z".to_owned(), "20231114".to_owned())
        );
    }

    #[test]
    fn an_endpoint_is_a_scheme_and_host_only() {
        assert_eq!(
            normalize_endpoint("https://s3.example.com/", false).unwrap(),
            "https://s3.example.com"
        );
        assert_eq!(
            normalize_endpoint("http://127.0.0.1:9000", true).unwrap(),
            "http://127.0.0.1:9000"
        );
        assert!(normalize_endpoint("http://127.0.0.1:9000", false).is_err());
        assert!(normalize_endpoint("https://s3.example.com/base", false).is_err());
        assert!(normalize_endpoint("ftp://s3.example.com", false).is_err());
        assert!(normalize_endpoint("https://169.254.169.254", false).is_err());
    }

    fn client(path_style: bool) -> S3Client {
        S3Client::new(
            reqwest::Client::new(),
            S3Config {
                endpoint: "https://s3.example.com".to_owned(),
                region: "us-east-1".to_owned(),
                bucket: "bucket".to_owned(),
                prefix: String::new(),
                path_style,
                credentials: Credentials::new("test-access-key", "test-secret-key"),
            },
        )
    }

    #[test]
    fn target_covers_path_style_and_virtual_host_canonical_uris() {
        let (url, host, canonical_uri) = client(true).target("a=1/x.jsonl.gz", &[]).unwrap();
        assert_eq!(url, "https://s3.example.com/bucket/a%3D1/x.jsonl.gz");
        assert_eq!(host, "s3.example.com");
        assert_eq!(canonical_uri, "/bucket/a%3D1/x.jsonl.gz");

        let (url, host, canonical_uri) = client(false)
            .target("a=1/x.jsonl.gz", &[("uploads".to_owned(), String::new())])
            .unwrap();
        assert_eq!(
            url,
            "https://bucket.s3.example.com/a%3D1/x.jsonl.gz?uploads="
        );
        assert_eq!(host, "bucket.s3.example.com");
        assert_eq!(canonical_uri, "/a%3D1/x.jsonl.gz");
    }
}
