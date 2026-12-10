//! `hyperion worker`: only the job loop, for a deployment that runs the worker beside the server.
use crate::exit;
use crate::logging;
use crate::serve::ServeError;

pub async fn run() -> u8 {
    logging::init();
    match start().await {
        Ok(()) => exit::OK,
        Err(error) => {
            eprintln!("hyperion worker: {}", crate::serve::describe(&error));
            error.exit_code()
        }
    }
}

async fn start() -> Result<(), ServeError> {
    // `create = false`: a worker must read the server's key, never invent one of its own.
    let config = hyperion_worker::WorkerConfig::from_env()?;
    hyperion_worker::run(config).await?;
    Ok(())
}
