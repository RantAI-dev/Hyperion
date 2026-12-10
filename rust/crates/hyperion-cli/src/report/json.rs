//! `--out`: the `RunReport` as JSON. One suite writes the object; several write an array of them.
use std::path::Path;

use hyperion_eval::RunReport;

/// Writes the reports, creating missing parent directories.
///
/// # Errors
/// Any I/O or serialisation failure, worded for a person.
pub fn write(path: &Path, reports: &[RunReport]) -> Result<(), String> {
    // Serialise the report itself, not a `Value`: serde keeps the field order a person reads.
    let text = match reports {
        [one] => serde_json::to_string_pretty(one),
        _ => serde_json::to_string_pretty(reports),
    }
    .map_err(|error| format!("{}: {error}", path.display()))?;
    write_text(path, &format!("{text}\n"))
}

/// Reads a report written by [`write`]. A single-object file is the common case; an array of
/// exactly one run is accepted so a multi-suite file can still be gated one suite at a time.
///
/// # Errors
/// A missing file, invalid JSON, an array holding more than one run, or a value that is not a run
/// report.
pub fn read(path: &Path) -> Result<RunReport, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("{}: not a run report: {error}", path.display()))?;
    let single = match value {
        serde_json::Value::Array(items) => {
            if items.len() != 1 {
                return Err(format!(
                    "{}: holds {} runs; hyperion gate reads one run at a time",
                    path.display(),
                    items.len()
                ));
            }
            items.into_iter().next().unwrap_or(serde_json::Value::Null)
        }
        other => other,
    };
    serde_json::from_value(single)
        .map_err(|error| format!("{}: not a run report: {error}", path.display()))
}

/// Writes any report text, creating missing parent directories.
///
/// # Errors
/// Any I/O failure, worded for a person.
pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]
    use super::{read, write, write_text};
    use crate::report::fixture;

    #[test]
    fn one_run_round_trips_as_an_object() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/report.json");
        write(&path, &[fixture::report()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with('{'));
        assert!(text.contains("\"suiteKey\": \"support-bot\""));
        assert!(text.contains("\"startedAt\": \"2026-12-11T08:30:00.000Z\""));
        let back = read(&path).unwrap();
        assert_eq!(back, fixture::report());
    }

    #[test]
    fn several_runs_write_an_array() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        write(&path, &[fixture::report(), fixture::other_report()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with('['));
        let error = read(&path).unwrap_err();
        assert!(error.contains("holds 2 runs"), "{error}");
    }

    #[test]
    fn a_single_iteration_of_an_array_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        let text = serde_json::to_string(&vec![fixture::report()]).unwrap();
        std::fs::write(&path, text).unwrap();
        assert_eq!(read(&path).unwrap().suite_key, "support-bot");
    }

    #[test]
    fn a_missing_or_invalid_file_names_itself() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.json");
        let error = read(&missing).unwrap_err();
        assert!(error.contains("nope.json"), "{error}");
        let bogus = dir.path().join("bogus.json");
        std::fs::write(&bogus, "{\"suiteKey\": 3}").unwrap();
        let error = read(&bogus).unwrap_err();
        assert!(error.contains("not a run report"), "{error}");
    }

    #[test]
    fn write_text_creates_parent_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/report.xml");
        write_text(&path, "<x/>").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "<x/>");
    }
}
