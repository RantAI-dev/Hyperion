//! Turning the body of `POST /otlp/v1/traces` into the OTLP message.

use prost::Message as _;

use crate::error::IngestError;
use crate::limits::Limits;
use crate::model::Encoding;

/// Parses an OTLP/HTTP trace export body with the default [`Limits`].
///
/// A body bigger than [`Limits::max_body_bytes`](crate::Limits::max_body_bytes) is rejected before
/// parsing, but that check sees the **decompressed** bytes the caller already produced. The caller
/// must cap the decompressed size while reading too, or a compression bomb reaches this function
/// with an enormous allocation behind it.
///
/// A field-level type error (`"kind": "SPAN_KIND_CLIENT"`, `"startTimeUnixNano": "abc"`, an
/// out-of-range integer) fails the whole request: OTLP/JSON has one type per field and a span is
/// not parsed field by field. A well-formed body with no resource spans is
/// [`IngestError::Empty`]. Individual spans inside a well-formed resource are validated one by one
/// in [`normalise`](crate::normalise), where one bad span does not lose the rest.
pub fn decode(
    body: &[u8],
    encoding: Encoding,
) -> Result<crate::ExportTraceServiceRequest, IngestError> {
    decode_with_limits(body, encoding, &Limits::default())
}

/// [`decode`] with the caller's configured limits.
pub fn decode_with_limits(
    body: &[u8],
    encoding: Encoding,
    limits: &Limits,
) -> Result<crate::ExportTraceServiceRequest, IngestError> {
    if body.len() > limits.max_body_bytes {
        return Err(IngestError::BodyTooLarge);
    }
    let request = match encoding {
        Encoding::Protobuf => {
            crate::ExportTraceServiceRequest::decode(body).map_err(IngestError::Protobuf)?
        }
        Encoding::Json => serde_json::from_slice(body).map_err(IngestError::Json)?,
    };
    // An empty body is the protobuf default message and means "nothing"; a non-empty body that
    // parses to no resource spans is a caller mistake the API should answer with a clear 400.
    if request.resource_spans.is_empty() && !body.is_empty() {
        return Err(IngestError::Empty);
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "tests")]

    use super::*;

    #[test]
    fn empty_protobuf_body_is_an_empty_export() {
        let request = decode(&[], Encoding::Protobuf).expect("empty protobuf is a default message");
        assert!(request.resource_spans.is_empty());
    }

    #[test]
    fn malformed_protobuf_is_an_error() {
        let error = decode(&[0x0f, 0xff], Encoding::Protobuf).expect_err("wire type 7 is invalid");
        assert!(matches!(error, IngestError::Protobuf(_)));
    }

    #[test]
    fn malformed_json_is_an_error() {
        let error = decode(b"{not json", Encoding::Json).expect_err("not JSON");
        assert!(matches!(error, IngestError::Json(_)));
    }

    #[test]
    fn empty_json_body_is_an_error() {
        assert!(decode(b"", Encoding::Json).is_err());
    }

    #[test]
    fn a_body_with_no_resource_spans_is_empty() {
        let error = decode(b"{}", Encoding::Json).expect_err("nothing to store");
        assert!(matches!(error, IngestError::Empty));
    }

    #[test]
    fn a_body_over_the_limit_is_rejected_before_parsing() {
        let limits = Limits {
            max_body_bytes: 1,
            ..Limits::default()
        };
        let error = decode_with_limits(b"{}", Encoding::Json, &limits)
            .expect_err("over the configured limit");
        assert!(matches!(error, IngestError::BodyTooLarge));
    }

    #[test]
    fn json_ids_are_hex_strings() {
        let body = br#"{"resourceSpans":[{"scopeSpans":[{"spans":[
            {"traceId":"5b8efff798038103d269b633813fc60c","spanId":"eee19b7ec3c1b174",
             "name":"chat","startTimeUnixNano":"1","endTimeUnixNano":"2"}]}]}]}"#;
        let request = decode(body, Encoding::Json).expect("the OTLP/JSON ids are hex");
        let span = request
            .resource_spans
            .first()
            .and_then(|resource| resource.scope_spans.first())
            .and_then(|scope| scope.spans.first())
            .expect("one span");
        assert_eq!(span.trace_id.len(), 16);
        assert_eq!(span.span_id.len(), 8);
    }
}
