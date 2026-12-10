//! Suite loading: parse YAML, follow `extends` through local files, apply inheritance.
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use hyperion_core::{CasePolicy, SuiteSpec, inherit};

/// A suite file that could not be read, parsed, resolved or inherited.
#[derive(Debug)]
pub enum LoadError {
    Read { path: PathBuf, message: String },
    Suite { path: PathBuf, message: String },
    Remote { path: PathBuf, entry: String },
    Cycle { path: PathBuf },
    Inherit { path: PathBuf, message: String },
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, message } => write!(formatter, "{}: {message}", path.display()),
            Self::Suite { path, message } => write!(formatter, "{}: {message}", path.display()),
            Self::Remote { path, entry } => write!(
                formatter,
                "{}: extends \"{entry}\"; only local suite files can be extended",
                path.display()
            ),
            Self::Cycle { path } => {
                write!(
                    formatter,
                    "{}: extends itself through a cycle",
                    path.display()
                )
            }
            Self::Inherit { path, message } => write!(formatter, "{}: {message}", path.display()),
        }
    }
}

/// A suite with its inheritance applied, and the cases the gate must hold onto.
#[derive(Debug)]
pub struct LoadedSuite {
    pub suite: SuiteSpec,
    pub required_case_keys: BTreeSet<String>,
}

/// Reads `path`, resolves its `extends` chain root first and applies it.
///
/// # Errors
/// `Read` for a missing or unreadable file, `Suite` for YAML or validation errors, `Remote` for a
/// non-local `extends`, `Cycle` when a chain loops, `Inherit` when a child removes or rewrites a
/// required case.
pub fn load(path: &Path) -> Result<LoadedSuite, LoadError> {
    let canonical = std::fs::canonicalize(path).map_err(|error| LoadError::Read {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let chain = resolve_chain(&canonical, &mut Vec::new())?;
    let resolved = inherit::resolve(&chain).map_err(|error| LoadError::Inherit {
        path: canonical.clone(),
        message: error.to_string(),
    })?;
    let required_case_keys = resolved
        .spec
        .cases
        .iter()
        .filter(|case| case.policy == CasePolicy::Required)
        .map(|case| case.key.clone())
        .collect();
    Ok(LoadedSuite {
        suite: resolved.spec,
        required_case_keys,
    })
}

fn resolve_chain(path: &Path, stack: &mut Vec<PathBuf>) -> Result<Vec<SuiteSpec>, LoadError> {
    let canonical = std::fs::canonicalize(path).map_err(|error| LoadError::Read {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    if stack.contains(&canonical) {
        return Err(LoadError::Cycle { path: canonical });
    }
    let text = std::fs::read_to_string(&canonical).map_err(|error| LoadError::Read {
        path: canonical.clone(),
        message: error.to_string(),
    })?;
    let spec = SuiteSpec::from_yaml(&text).map_err(|error| LoadError::Suite {
        path: canonical.clone(),
        message: error.to_string(),
    })?;

    stack.push(canonical.clone());
    let mut chain = Vec::new();
    for entry in &spec.extends {
        if entry.contains("://") {
            return Err(LoadError::Remote {
                path: canonical,
                entry: entry.clone(),
            });
        }
        // `extends` is relative to the file that declares it, like an include.
        let parent = canonical
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(entry);
        chain.extend(resolve_chain(&parent, stack)?);
    }
    stack.pop();
    chain.push(spec);
    Ok(chain)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]
    use super::load;

    const BASE: &str = r"
version: 1
key: base
name: Base suite
cases:
  - key: shared
    policy: required
    input: hello
    assert:
      - type: icontains
        value: hi
";

    const CHILD: &str = r"
version: 1
key: child
name: Child suite
extends: [base.yaml]
cases:
  - key: own
    input: hi
";

    fn write(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn extends_merges_parent_cases_before_the_childs() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "base.yaml", BASE);
        let child = write(dir.path(), "child.yaml", CHILD);
        let loaded = load(&child).unwrap();
        let keys: Vec<&str> = loaded
            .suite
            .cases
            .iter()
            .map(|case| case.key.as_str())
            .collect();
        assert_eq!(keys, vec!["shared", "own"]);
        assert!(loaded.required_case_keys.contains("shared"));
        assert!(!loaded.required_case_keys.contains("own"));
        assert!(
            loaded.suite.extends.is_empty(),
            "the chain is resolved, not stored"
        );
    }

    #[test]
    fn a_chain_nests_and_resolves_root_first() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "base.yaml", BASE);
        write(
            dir.path(),
            "middle.yaml",
            "version: 1\nkey: middle\nname: Middle\nextends: [base.yaml]\ncases:\n  - key: middle\n    input: hi\n",
        );
        let leaf = write(
            dir.path(),
            "leaf.yaml",
            "version: 1\nkey: leaf\nname: Leaf\nextends: [middle.yaml]\ncases:\n  - key: leaf\n    input: hi\n",
        );
        let loaded = load(&leaf).unwrap();
        let keys: Vec<&str> = loaded
            .suite
            .cases
            .iter()
            .map(|case| case.key.as_str())
            .collect();
        assert_eq!(keys, vec!["shared", "middle", "leaf"]);
    }

    #[test]
    fn a_missing_parent_names_the_parent_file() {
        let dir = tempfile::tempdir().unwrap();
        let child = write(dir.path(), "child.yaml", CHILD);
        let error = load(&child).unwrap_err().to_string();
        assert!(error.contains("base.yaml"), "{error}");
    }

    #[test]
    fn extends_only_reads_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let child = write(
            dir.path(),
            "child.yaml",
            "version: 1\nkey: child\nname: Child\nextends: [\"https://example.com/base.yaml\"]\ncases: []\n",
        );
        let error = load(&child).unwrap_err().to_string();
        assert!(error.contains("only local"), "{error}");
    }

    #[test]
    fn a_cycle_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(
            dir.path(),
            "a.yaml",
            "version: 1\nkey: a\nname: A\nextends: [b.yaml]\ncases: []\n",
        );
        write(
            dir.path(),
            "b.yaml",
            "version: 1\nkey: b\nname: B\nextends: [a.yaml]\ncases: []\n",
        );
        let error = load(&a).unwrap_err().to_string();
        assert!(error.contains("cycle"), "{error}");
    }

    #[test]
    fn an_invalid_suite_reports_its_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            dir.path(),
            "bad.yaml",
            "version: 1\nkey: NotKebab\nname: Bad\ncases: []\n",
        );
        let error = load(&path).unwrap_err().to_string();
        assert!(error.contains("/key"), "{error}");
        assert!(error.contains("lower kebab-case"), "{error}");
    }

    #[test]
    fn a_child_cannot_opt_out_of_a_required_case() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "base.yaml", BASE);
        let child = write(
            dir.path(),
            "child.yaml",
            "version: 1\nkey: child\nname: Child\nextends: [base.yaml]\noptOuts:\n  shared: not applicable\ncases: []\n",
        );
        let error = load(&child).unwrap_err().to_string();
        assert!(error.contains("required case"), "{error}");
    }
}
