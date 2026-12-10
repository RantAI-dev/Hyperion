//! `hyperion import`: turn a promptfoo or DeepEval test file into a Hyperion suite.
use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use hyperion_core::{from_deepeval, from_promptfoo};

use crate::exit;

/// The foreign formats the importers read.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Format {
    /// A promptfoo `promptfooconfig.yaml` (YAML or JSON).
    Promptfoo,
    /// A DeepEval dataset export (JSON).
    Deepeval,
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Source format.
    #[arg(value_enum, value_name = "FORMAT")]
    pub format: Format,
    /// The promptfoo YAML or DeepEval JSON file.
    #[arg(value_name = "FILE")]
    pub file: PathBuf,
    /// Write the suite here instead of stdout.
    #[arg(short, long, value_name = "SUITE")]
    pub out: Option<PathBuf>,
}

pub fn run(args: ImportArgs) -> u8 {
    match execute(&args) {
        Ok(()) => exit::OK,
        Err(message) => {
            eprintln!("hyperion import: {message}");
            exit::USAGE
        }
    }
}

fn execute(args: &ImportArgs) -> Result<(), String> {
    let text = std::fs::read_to_string(&args.file)
        .map_err(|error| format!("{}: {error}", args.file.display()))?;
    let key = suite_key(&args.file);
    let report = match args.format {
        Format::Promptfoo => from_promptfoo(&text, &key),
        Format::Deepeval => from_deepeval(&text, &key),
    }
    .map_err(|error| error.to_string())?;
    let yaml = serde_norway::to_string(&report.suite)
        .map_err(|error| format!("the suite could not be written: {error}"))?;

    for warning in &report.warnings {
        if warning.path.is_empty() {
            eprintln!("warning: {}", warning.message);
        } else {
            eprintln!("warning: {}: {}", warning.path, warning.message);
        }
    }
    match &args.out {
        Some(path) => write_suite(path, &yaml),
        None => std::io::stdout()
            .write_all(yaml.as_bytes())
            .map_err(|error| format!("stdout: {error}")),
    }
}

fn write_suite(path: &Path, yaml: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(path, yaml).map_err(|error| format!("{}: {error}", path.display()))
}

/// A suite key from the file's name: lower kebab-case, 1-64 characters.
fn suite_key(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("imported-suite");
    let mut slug = String::new();
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    let truncated: String = trimmed.chars().take(64).collect();
    let key = truncated.trim_end_matches('-');
    if key.is_empty() {
        "imported-suite".to_owned()
    } else {
        key.to_owned()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]
    use super::suite_key;
    use std::path::Path;

    #[test]
    fn a_file_name_becomes_a_valid_kebab_key() {
        assert_eq!(
            suite_key(Path::new("promptfoo-full.yaml")),
            "promptfoo-full"
        );
        assert_eq!(suite_key(Path::new("My Suite (v2).yaml")), "my-suite-v2");
        assert_eq!(suite_key(Path::new("!!!.yaml")), "imported-suite");
        assert!(
            suite_key(Path::new(&"a".repeat(80))).len() <= 64,
            "a key is at most 64 characters"
        );
    }
}
