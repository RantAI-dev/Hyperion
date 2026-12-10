//! `hyperion suite validate`: parse, validate and resolve every suite file named.
use std::path::PathBuf;

use clap::Args;

use crate::exit;
use crate::loader;

#[derive(Debug, Args)]
pub struct ValidateArgs {
    /// Suite files to check.
    #[arg(required = true, value_name = "FILE")]
    pub files: Vec<PathBuf>,
    /// Allow `extends` to reach a file outside the working directory.
    #[arg(long)]
    pub allow_extends_outside: bool,
}

pub fn validate(args: ValidateArgs) -> u8 {
    let mut failed = false;
    for path in &args.files {
        match loader::load(path, args.allow_extends_outside) {
            Ok(loaded) => println!(
                "{}: ok ({} case(s))",
                path.display(),
                loaded.suite.cases.len()
            ),
            Err(error) => {
                eprintln!("{error}");
                failed = true;
            }
        }
    }
    if failed { exit::USAGE } else { exit::OK }
}
