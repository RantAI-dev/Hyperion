//! `--out`: the `RunReport` as JSON. One suite writes the object; several write an array of them.
use std::path::Path;

use super::RunReport;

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
                    "{}: holds {} runs; read one run at a time",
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
    use std::path::{Path, PathBuf};

    /// A fresh directory under the system temporary directory, removed on drop. The report
    /// writers are testable without pulling in a temp-directory crate.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("hyperion-report-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn one_run_round_trips_as_an_object() {
        let dir = TempDir::new();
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
        let dir = TempDir::new();
        let path = dir.path().join("report.json");
        write(&path, &[fixture::report(), fixture::other_report()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with('['));
        let error = read(&path).unwrap_err();
        assert!(error.contains("holds 2 runs"), "{error}");
    }

    #[test]
    fn a_single_iteration_of_an_array_reads_back() {
        let dir = TempDir::new();
        let path = dir.path().join("report.json");
        let text = serde_json::to_string(&vec![fixture::report()]).unwrap();
        std::fs::write(&path, text).unwrap();
        assert_eq!(read(&path).unwrap().suite_key, "support-bot");
    }

    #[test]
    fn a_missing_or_invalid_file_names_itself() {
        let dir = TempDir::new();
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
        let dir = TempDir::new();
        let path = dir.path().join("a/b/report.xml");
        write_text(&path, "<x/>").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "<x/>");
    }

    #[test]
    fn skipped_required_is_written_only_when_the_filter_left_one_out() {
        let dir = TempDir::new();
        let empty = dir.path().join("empty.json");
        write(&empty, &[fixture::report()]).unwrap();
        let text = std::fs::read_to_string(&empty).unwrap();
        assert!(!text.contains("skippedRequired"), "{text}");

        let mut report = fixture::report();
        report.skipped_required = vec!["shipping-policy".to_owned()];
        let marked = dir.path().join("marked.json");
        write(&marked, std::slice::from_ref(&report)).unwrap();
        let text = std::fs::read_to_string(&marked).unwrap();
        assert!(text.contains("\"skippedRequired\""), "{text}");
        assert!(text.contains("shipping-policy"), "{text}");
        assert_eq!(
            read(&marked).unwrap().skipped_required,
            report.skipped_required
        );
    }
}
