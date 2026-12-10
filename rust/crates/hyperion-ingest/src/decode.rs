//! Turning the body of `POST /otlp/v1/traces` into the OTLP message.

use prost::Message as _;

use crate::error::IngestError;
use crate::model::Encoding;

/// Parses an OTLP/HTTP trace export body. A decode failure is the only error: a well-formed body
/// may still be empty, and its spans are validated one by one in [`normalise`](crate::normalise).
pub fn decode(
    body: &[u8],
    encoding: Encoding,
) -> Result<crate::ExportTraceServiceRequest, IngestError> {
    match encoding {
        Encoding::Protobuf => {
            crate::ExportTraceServiceRequest::decode(body).map_err(IngestError::Protobuf)
        }
        Encoding::Json => serde_json::from_slice(body).map_err(IngestError::Json),
    }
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
    fn an_empty_json_object_is_an_empty_export() {
        let request = decode(b"{}", Encoding::Json).expect("all fields have defaults");
        assert!(request.resource_spans.is_empty());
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
