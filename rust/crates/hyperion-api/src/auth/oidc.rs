//! The OpenID Connect half of SSO: discovery, the JWKS cache, PKCE, and ID token validation.
//!
//! Nothing here trusts the document or the token beyond what the specification promises. The
//! discovery document must name the issuer the admin configured; the token must be signed with a
//! key from that issuer's JWKS (RS256 or ES256 only), name this client as its audience, carry the
//! nonce this sign-in started with, and prove a verified email. Failures carry no token text.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::Utc;
use hyperion_providers::{EgressPolicy, ProviderError, build_client};
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use tokio::sync::Mutex;
/// How long a fetched JWKS is reused before it is fetched again.
const JWKS_TTL: Duration = Duration::from_secs(300);
/// How long any one call to the identity provider may take.
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// Clock skew allowed on `iat` and `exp`, in seconds.
const LEEWAY_SECONDS: u64 = 60;

/// How the client proves itself at the token endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientAuth {
    /// `Authorization: Basic base64(client_id:client_secret)`.
    Basic,
    /// `client_id` and `client_secret` in the form body.
    Post,
}

/// The parts of the discovery document this server uses.
#[derive(Debug, Clone, Deserialize)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
    #[serde(default)]
    pub token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// What a successful validation tells the caller.
#[derive(Debug, Clone)]
pub struct IdTokenClaims {
    pub subject: String,
    pub email: String,
    pub name: Option<String>,
}

/// Anything that stops a sign-in. The cause is for the log; a response carries a registry code.
#[derive(Debug, thiserror::Error)]
pub enum OidcError {
    #[error("the identity provider could not be reached: {0}")]
    Http(#[from] ProviderError),
    #[error("the identity provider answered with status {0}")]
    Status(u16),
    #[error("the discovery document is not valid JSON: {0}")]
    Document(#[source] serde_json::Error),
    #[error("the discovered issuer is not the configured one")]
    IssuerMismatch,
    #[error("the identity provider supports neither client_secret_basic nor client_secret_post")]
    NoClientAuth,
    #[error("the JWKS is not valid")]
    Jwks,
    #[error("the token endpoint answered without an ID token")]
    TokenResponse,
    #[error("no signing key matches the token's kid")]
    UnknownKey,
    #[error("the token header could not be read: {0}")]
    Header(#[source] jsonwebtoken::errors::Error),
    #[error("the token is not signed with RS256 or ES256")]
    UnsupportedAlgorithm,
    #[error("the token has no kid")]
    MissingKid,
    #[error("the token is not valid: {0}")]
    Token(#[source] jsonwebtoken::errors::Error),
    #[error("the token is missing a claim the sign-in needs")]
    Claims,
    #[error("the token nonce is not the one this sign-in started with")]
    Nonce,
    #[error("the token was issued in the future")]
    IssuedInFuture,
}

/// Reads and checks `<issuer>/.well-known/openid-configuration`.
///
/// # Errors
/// [`OidcError`] when the document cannot be read, is not shaped like the specification says, or
/// names another issuer.
pub async fn discover(policy: &EgressPolicy, issuer: &str) -> Result<Discovery, OidcError> {
    let client = build_client(policy)?;
    let response = client
        .get(well_known_url(issuer))
        .timeout(HTTP_TIMEOUT)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(ProviderError::Network)?;
    if !response.status().is_success() {
        return Err(OidcError::Status(response.status().as_u16()));
    }
    let text = response.text().await.map_err(ProviderError::Network)?;
    let document: Discovery = serde_json::from_str(&text).map_err(OidcError::Document)?;
    if document.issuer != issuer {
        return Err(OidcError::IssuerMismatch);
    }
    if client_auth(&document).is_none() {
        return Err(OidcError::NoClientAuth);
    }
    Ok(document)
}

/// Where the discovery document sits for an issuer, which may carry a trailing slash.
#[must_use]
pub fn well_known_url(issuer: &str) -> String {
    if issuer.ends_with('/') {
        format!("{issuer}.well-known/openid-configuration")
    } else {
        format!("{issuer}/.well-known/openid-configuration")
    }
}

/// `client_secret_basic` when the provider lists it, then `client_secret_post`. A provider that
/// lists neither, or lists nothing, gets basic: that is the one the specification requires.
#[must_use]
pub fn client_auth(document: &Discovery) -> Option<ClientAuth> {
    let methods = document.token_endpoint_auth_methods_supported.as_deref();
    match methods {
        None => Some(ClientAuth::Basic),
        Some(methods) if methods.iter().any(|method| method == "client_secret_basic") => {
            Some(ClientAuth::Basic)
        }
        Some(methods) if methods.iter().any(|method| method == "client_secret_post") => {
            Some(ClientAuth::Post)
        }
        Some(_) => None,
    }
}

/// A URL-safe base64 token, `bytes` random bytes long before encoding.
#[must_use]
pub fn random_token(bytes: usize) -> String {
    let mut raw = vec![0_u8; bytes];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut raw);
    crate::crypto::encode_token(&raw)
}

/// The S256 PKCE challenge for a verifier: base64url(sha256(verifier)).
#[must_use]
pub fn code_challenge(verifier: &str) -> String {
    crate::crypto::encode_token(&crate::crypto::sha256(verifier.as_bytes()))
}

/// Percent-encoding for a query value: every byte outside the unreserved set.
#[must_use]
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The JWKS keys fetched for each `jwks_uri`, reused until [`JWKS_TTL`] passes.
#[derive(Debug, Default)]
pub struct JwksCache {
    entries: Mutex<HashMap<String, CachedJwks>>,
}

#[derive(Debug)]
struct CachedJwks {
    set: JwkSet,
    fetched_at: Instant,
}

impl JwksCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The key `kid` names, from the cache when it holds it. An unknown kid is one refetch, as a
    /// provider that rotated its keys is the ordinary reason for it.
    async fn key(
        &self,
        policy: &EgressPolicy,
        jwks_uri: &str,
        kid: &str,
    ) -> Result<jsonwebtoken::jwk::Jwk, OidcError> {
        if let Some(key) = self.cached_key(jwks_uri, kid).await {
            return Ok(key);
        }
        let set = fetch_jwks(policy, jwks_uri).await?;
        let found = set.find(kid).cloned();
        self.store(jwks_uri, set).await;
        if let Some(key) = found {
            return Ok(key);
        }
        // One more fetch, for a provider that rotated between the two sign-ins.
        let set = fetch_jwks(policy, jwks_uri).await?;
        let found = set.find(kid).cloned();
        self.store(jwks_uri, set).await;
        found.ok_or(OidcError::UnknownKey)
    }

    async fn cached_key(&self, jwks_uri: &str, kid: &str) -> Option<jsonwebtoken::jwk::Jwk> {
        let entries = self.entries.lock().await;
        let entry = entries.get(jwks_uri)?;
        if entry.fetched_at.elapsed() > JWKS_TTL {
            return None;
        }
        entry.set.find(kid).cloned()
    }

    async fn store(&self, jwks_uri: &str, set: JwkSet) {
        let mut entries = self.entries.lock().await;
        entries.insert(
            jwks_uri.to_owned(),
            CachedJwks {
                set,
                fetched_at: Instant::now(),
            },
        );
    }
}

/// Everything the authorization code exchange needs.
pub struct ExchangeInput<'a> {
    pub policy: &'a EgressPolicy,
    pub token_endpoint: &'a str,
    pub auth: ClientAuth,
    pub client_id: &'a str,
    pub client_secret: &'a str,
    pub code: &'a str,
    pub redirect_uri: &'a str,
    pub code_verifier: &'a str,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    #[serde(default)]
    id_token: Option<String>,
}

/// Redeems an authorization code for the ID token it was issued with.
///
/// # Errors
/// [`OidcError`] when the token endpoint cannot be reached, refuses the code, or answers without
/// an ID token. The answer is never logged: it carries tokens.
pub async fn exchange_code(input: ExchangeInput<'_>) -> Result<String, OidcError> {
    let client = build_client(input.policy)?;
    let mut form = vec![
        ("grant_type", "authorization_code".to_owned()),
        ("code", input.code.to_owned()),
        ("redirect_uri", input.redirect_uri.to_owned()),
        ("client_id", input.client_id.to_owned()),
        ("code_verifier", input.code_verifier.to_owned()),
    ];
    if input.auth == ClientAuth::Post {
        form.push(("client_secret", input.client_secret.to_owned()));
    }
    let body = form
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let mut request = client
        .post(input.token_endpoint)
        .timeout(HTTP_TIMEOUT)
        .header("accept", "application/json")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body);
    if input.auth == ClientAuth::Basic {
        // RFC 6749 2.3.1: each component is form-encoded before the pair is base64-encoded.
        request = request.basic_auth(
            percent_encode(input.client_id),
            Some(percent_encode(input.client_secret)),
        );
    }
    let response = request.send().await.map_err(ProviderError::Network)?;
    if !response.status().is_success() {
        return Err(OidcError::Status(response.status().as_u16()));
    }
    let text = response.text().await.map_err(ProviderError::Network)?;
    let body: TokenResponse = serde_json::from_str(&text).map_err(|_| OidcError::TokenResponse)?;
    body.id_token
        .filter(|token| !token.is_empty())
        .ok_or(OidcError::TokenResponse)
}

async fn fetch_jwks(policy: &EgressPolicy, jwks_uri: &str) -> Result<JwkSet, OidcError> {
    let client = build_client(policy)?;
    let response = client
        .get(jwks_uri)
        .timeout(HTTP_TIMEOUT)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(ProviderError::Network)?;
    if !response.status().is_success() {
        return Err(OidcError::Status(response.status().as_u16()));
    }
    let text = response.text().await.map_err(ProviderError::Network)?;
    serde_json::from_str(&text).map_err(|_| OidcError::Jwks)
}

/// Everything a token has to satisfy for one sign-in.
pub struct TokenInput<'a> {
    pub policy: &'a EgressPolicy,
    pub cache: &'a JwksCache,
    pub id_token: &'a str,
    pub issuer: &'a str,
    pub jwks_uri: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
}

#[derive(Debug, Deserialize)]
struct RawClaims {
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    aud: Option<serde_json::Value>,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    iat: Option<i64>,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<bool>,
    #[serde(default)]
    name: Option<String>,
}

/// Verifies an ID token and checks every claim this server depends on.
///
/// # Errors
/// [`OidcError`] naming which check refused the token. The text never contains the token.
pub async fn verify_id_token(input: TokenInput<'_>) -> Result<IdTokenClaims, OidcError> {
    let header = decode_header(input.id_token).map_err(OidcError::Header)?;
    if !matches!(header.alg, Algorithm::RS256 | Algorithm::ES256) {
        return Err(OidcError::UnsupportedAlgorithm);
    }
    let kid = header.kid.ok_or(OidcError::MissingKid)?;
    let jwk = input.cache.key(input.policy, input.jwks_uri, &kid).await?;
    let key = DecodingKey::from_jwk(&jwk).map_err(OidcError::Token)?;

    let mut validation = Validation::new(header.alg);
    validation.set_audience(&[input.client_id]);
    validation.set_issuer(&[input.issuer]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    validation.leeway = LEEWAY_SECONDS;
    let token = decode::<RawClaims>(input.id_token, &key, &validation).map_err(OidcError::Token)?;
    let claims = token.claims;

    if claims.aud.as_ref().is_some_and(is_multiple_audience)
        && claims.azp.as_deref() != Some(input.client_id)
    {
        return Err(OidcError::Claims);
    }
    let subject = claims
        .sub
        .filter(|value| !value.trim().is_empty())
        .ok_or(OidcError::Claims)?;
    let issued_at = claims.iat.ok_or(OidcError::Claims)?;
    if issued_at > Utc::now().timestamp() + i64::try_from(LEEWAY_SECONDS).unwrap_or(60) {
        return Err(OidcError::IssuedInFuture);
    }
    if claims.nonce.as_deref() != Some(input.nonce) {
        return Err(OidcError::Nonce);
    }
    if claims.email_verified != Some(true) {
        return Err(OidcError::Claims);
    }
    let email = claims
        .email
        .map(|value| value.trim().to_owned())
        .filter(|value| is_email(value))
        .ok_or(OidcError::Claims)?;
    Ok(IdTokenClaims {
        subject,
        email,
        name: claims
            .name
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
    })
}

/// Whether the `aud` claim names more than one audience, which makes `azp` mandatory.
fn is_multiple_audience(audience: &serde_json::Value) -> bool {
    audience.as_array().is_some_and(|values| values.len() > 1)
}

fn is_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !email.contains(char::is_whitespace)
        && email.chars().count() <= 320
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn the_pkce_challenge_matches_the_specification_example() {
        // RFC 7636 appendix B.
        assert_eq!(
            code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn a_well_known_url_keeps_a_trailing_slash_out_of_the_middle() {
        assert_eq!(
            well_known_url("https://idp.example.com"),
            "https://idp.example.com/.well-known/openid-configuration"
        );
        assert_eq!(
            well_known_url("https://idp.example.com/"),
            "https://idp.example.com/.well-known/openid-configuration"
        );
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(
            percent_encode("openid email profile"),
            "openid%20email%20profile"
        );
        assert_eq!(percent_encode("a/b?c=d"), "a%2Fb%3Fc%3Dd");
        assert_eq!(percent_encode("-._~"), "-._~");
    }

    #[test]
    fn a_provider_without_a_list_is_basic_and_post_is_a_fallback() {
        let mut document = Discovery {
            issuer: "https://idp.example.com".into(),
            authorization_endpoint: String::new(),
            token_endpoint: String::new(),
            jwks_uri: String::new(),
            token_endpoint_auth_methods_supported: None,
        };
        assert_eq!(client_auth(&document), Some(ClientAuth::Basic));
        document.token_endpoint_auth_methods_supported = Some(vec!["client_secret_post".into()]);
        assert_eq!(client_auth(&document), Some(ClientAuth::Post));
        document.token_endpoint_auth_methods_supported = Some(vec!["private_key_jwt".into()]);
        assert_eq!(client_auth(&document), None);
    }
}
