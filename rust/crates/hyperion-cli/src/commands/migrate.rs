//! `hyperion migrate`: apply the forward-only migrations with `HYPERION_DATABASE_URL` and exit.
use crate::exit;
use crate::logging;
use crate::serve::ServeError;

pub async fn run() -> u8 {
    logging::init();
    match apply().await {
        Ok(()) => exit::OK,
        Err(error) => {
            eprintln!("hyperion migrate: {}", crate::serve::describe(&error));
            error.exit_code()
        }
    }
}

async fn apply() -> Result<(), ServeError> {
    // The same configuration `serve` reads, including the key file it may create: a deployment
    // can migrate before it ever starts the server and still have the key the server will use.
    let api = hyperion_api::ApiConfig::from_env()?;
    let db = hyperion_db::Db::connect(&api.database_url, 2).await?;
    let version = db.migrate().await?;
    println!("schema version {version}");
    Ok(())
}
