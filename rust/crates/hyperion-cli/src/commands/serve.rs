//! `hyperion serve`: migrate, then the API, with the worker in the same process when asked.
use clap::Args;

use crate::exit;
use crate::logging;
use crate::serve::{self, ServeError};

#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Run the job worker in this process too, sharing one shutdown signal with the server.
    #[arg(long)]
    pub with_worker: bool,
}

pub async fn run(args: ServeArgs) -> u8 {
    logging::init();
    match start(&args).await {
        Ok(()) => exit::OK,
        Err(error) => {
            eprintln!("hyperion serve: {}", serve::describe(&error));
            error.exit_code()
        }
    }
}

async fn start(args: &ServeArgs) -> Result<(), ServeError> {
    // The server owns the encryption key: it creates one when neither the variable nor the data
    // directory has it, and a worker in this process then reads what it wrote.
    let api = hyperion_api::ApiConfig::from_env()?;
    let worker = if args.with_worker {
        Some(hyperion_worker::WorkerConfig::from_env()?)
    } else {
        None
    };
    let db = hyperion_db::Db::connect(&api.database_url, 10).await?;
    let listener = hyperion_api::bind(api.listen).await?;
    serve::run(
        db,
        api,
        worker,
        listener,
        hyperion_worker::shutdown_signal(),
    )
    .await
}
