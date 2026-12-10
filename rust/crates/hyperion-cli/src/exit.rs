//! Exit codes, as docs/conventions.md and the brief define them.

/// The run finished and, when a gate was asked for, it passed.
pub const OK: u8 = 0;
/// The gate ran and failed.
pub const GATE_FAILED: u8 = 1;
/// The command line, a suite file or a target/judge configuration is wrong.
pub const USAGE: u8 = 2;
/// The run could not be completed, errored or was cancelled.
pub const RUN_ERROR: u8 = 3;
