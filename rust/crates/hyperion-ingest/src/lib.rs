//! Turns an OTLP/HTTP trace export into the rows the `spans` and `traces` tables hold.
//!
//! Nothing here does I/O. [`decode`] parses the body of `POST /otlp/v1/traces` (protobuf or
//! JSON) into an [`ExportTraceServiceRequest`]; [`normalise`] maps each span to a [`SpanRow`] and
//! each trace in the request to one [`TraceDelta`]. The API writes the rows; the merge rule for
//! deltas is documented on [`TraceDelta`].
//!
//! Deltas are not idempotent. The API must upsert spans by `(traceId, spanId)` and then recompute
//! each trace's token and cost totals from the stored spans with [`trace_totals`], because the
//! same trace arrives across requests and a parent may be stored after its children.
//!
//! A body comes from someone else's process, so every field may be missing, malformed or hostile:
//! the body size, ids, timestamps, attribute counts and key lengths, event counts and text are
//! capped, nesting depth is bounded, and no input makes this crate panic.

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
mod totals;
mod truncate;
mod value;

pub use cost::CostFn;
pub use decode::{decode, decode_with_limits};
pub use error::{IngestError, RejectReason};
pub use limits::Limits;
pub use model::{Batch, Encoding, Rejection, SpanKind, SpanRow, SpanStatus, TraceDelta};
pub use normalise::normalise;
pub use totals::{Totals, trace_model, trace_totals};

/// The OTLP/HTTP trace export message, re-exported so a caller needs one import.
pub use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
