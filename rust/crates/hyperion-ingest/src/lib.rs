//! Turns an OTLP/HTTP trace export into the rows the `spans` and `traces` tables hold.
//!
//! Nothing here does I/O. [`decode`] parses the body of `POST /otlp/v1/traces` (protobuf or
//! JSON) into an [`ExportTraceServiceRequest`]; [`normalise`] maps each span to a [`SpanRow`] and
//! each trace in the request to one [`TraceDelta`]. The API writes the rows; the merge rule for
//! deltas is documented on [`TraceDelta`].
//!
//! A body comes from someone else's process, so every field may be missing, malformed or hostile:
//! ids and timestamps are checked, text and attributes are capped, and no input makes this crate
//! panic.

mod attributes;
mod cost;
mod decode;
mod error;
mod limits;
mod mapping;
mod model;
mod normalise;
mod text;
mod time;
mod truncate;
mod value;

pub use cost::CostFn;
pub use decode::decode;
pub use error::{IngestError, RejectReason};
pub use limits::Limits;
pub use model::{Batch, Encoding, Rejection, SpanKind, SpanRow, SpanStatus, TraceDelta};
pub use normalise::normalise;

/// The OTLP/HTTP trace export message, re-exported so a caller needs one import.
pub use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
