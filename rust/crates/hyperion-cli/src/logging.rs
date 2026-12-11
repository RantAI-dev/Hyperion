//! One JSON object per line on stdout, filtered by `RUST_LOG` (default `info`). Local commands
//! keep writing a person's progress to stderr; the server and the worker log here.

use tracing_subscriber::EnvFilter;

/// Installs the subscriber. A second call in the same process is ignored, so an in-process test
/// does not fight the harness over the global subscriber.
pub fn init() {
    subscriber(std::io::stdout)
}

/// The same subscriber on stderr, for the process whose stdout is a protocol stream (the MCP
/// stdio server): nothing but the stream may reach stdout.
pub fn init_stderr() {
    subscriber(std::io::stderr)
}

fn subscriber<W>(writer: W)
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_env_filter(filter)
        .with_writer(writer)
        .try_init();
}
