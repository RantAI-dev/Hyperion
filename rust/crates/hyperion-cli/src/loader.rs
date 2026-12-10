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
    Outside { path: PathBuf },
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
            Self::Outside { path } => write!(
                formatter,
                "{}: extends a file outside the working directory; pass --allow-extends-outside to allow it",
                path.display()
            ),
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
/// An `extends` path must stay inside the working directory unless `allow_outside` is set, so a
/// suite checked into a repository cannot pull in a file from the rest of the machine.
///
/// # Errors
/// `Read` for a missing or unreadable file, `Suite` for YAML or validation errors, `Remote` for a
/// non-local `extends`, `Cycle` when a chain loops, `Outside` for an `extends` path that escapes
/// the working directory, `Inherit` when a child removes or rewrites a required case.
pub fn load(path: &Path, allow_outside: bool) -> Result<LoadedSuite, LoadError> {
    let root = std::env::current_dir().map_err(|error| LoadError::Read {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    load_in(path, &root, allow_outside)
}

/// [`load`] with the containment root passed in, so tests do not depend on the process directory.
fn load_in(path: &Path, root: &Path, allow_outside: bool) -> Result<LoadedSuite, LoadError> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let canonical = std::fs::canonicalize(path).map_err(|error| LoadError::Read {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let chain = resolve_chain(&canonical, &root, allow_outside, &mut Vec::new())?;
    let resolved = inherit::resolve(&chain).map_err(|error| LoadError::Inherit {
        path: canonical.clone(),
        message: error.to_string(),
    })?;
    resolved.spec.validate().map_err(|error| LoadError::Suite {
        path: canonical,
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

fn resolve_chain(
    path: &Path,
    root: &Path,
    allow_outside: bool,
    stack: &mut Vec<PathBuf>,
) -> Result<Vec<SuiteSpec>, LoadError> {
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
    // A child may declare no cases of its own and only extend; `load_in` validates the resolved
    // suite, so parsing must not insist on cases here.
    let spec: SuiteSpec = serde_norway::from_str(&text).map_err(|error| LoadError::Suite {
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
        let parent = std::fs::canonicalize(&parent).map_err(|error| LoadError::Read {
            path: parent.clone(),
            message: error.to_string(),
        })?;
        if !allow_outside && !parent.starts_with(root) {
            return Err(LoadError::Outside { path: parent });
        }
        chain.extend(resolve_chain(&parent, root, allow_outside, stack)?);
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
    use super::load_in;
    use std::path::Path;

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

    fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn suite_with_extends(extends: &str) -> String {
        format!(
            "version: 1\nkey: child\nname: Child\nextends: [\"{extends}\"]\ncases:\n  - key: own\n    input: hi\n"
        )
    }

    #[test]
    fn extends_merges_parent_cases_before_the_childs() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "base.yaml", BASE);
        let child = write(dir.path(), "child.yaml", CHILD);
        let loaded = load_in(&child, dir.path(), false).unwrap();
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
        let loaded = load_in(&leaf, dir.path(), false).unwrap();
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
        let error = load_in(&child, dir.path(), false).unwrap_err().to_string();
        assert!(error.contains("base.yaml"), "{error}");
    }

    #[test]
    fn extends_only_reads_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let child = write(
            dir.path(),
            "child.yaml",
            "version: 1\nkey: child\nname: Child\nextends: [\"https://example.com/base.yaml\"]\ncases:\n  - key: own\n    input: hi\n",
        );
        let error = load_in(&child, dir.path(), false).unwrap_err().to_string();
        assert!(error.contains("only local"), "{error}");
    }

    #[test]
    fn a_cycle_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(
            dir.path(),
            "a.yaml",
            "version: 1\nkey: a\nname: A\nextends: [b.yaml]\ncases:\n  - key: a\n    input: hi\n",
        );
        write(
            dir.path(),
            "b.yaml",
            "version: 1\nkey: b\nname: B\nextends: [a.yaml]\ncases:\n  - key: b\n    input: hi\n",
        );
        let error = load_in(&a, dir.path(), false).unwrap_err().to_string();
        assert!(error.contains("cycle"), "{error}");
    }

    #[test]
    fn an_invalid_suite_reports_its_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            dir.path(),
            "bad.yaml",
            "version: 1\nkey: NotKebab\nname: Bad\ncases:\n  - key: own\n    input: hi\n",
        );
        let error = load_in(&path, dir.path(), false).unwrap_err().to_string();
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
            "version: 1\nkey: child\nname: Child\nextends: [base.yaml]\noptOuts:\n  shared: not applicable\ncases:\n  - key: own\n    input: hi\n",
        );
        let error = load_in(&child, dir.path(), false).unwrap_err().to_string();
        assert!(error.contains("required case"), "{error}");
    }

    #[test]
    fn an_extends_path_may_not_escape_the_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        write(temp.path(), "escape.yaml", BASE);
        let child = write(&root, "child.yaml", &suite_with_extends("../escape.yaml"));

        let error = load_in(&child, &root, false).unwrap_err().to_string();
        assert!(error.contains("outside the working directory"), "{error}");
        // The same file loads when the caller allows it.
        assert!(load_in(&child, &root, true).is_ok());
    }

    #[test]
    fn an_absolute_extends_outside_the_root_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let outside = write(temp.path(), "absolute.yaml", BASE);
        let child = write(
            &root,
            "child.yaml",
            &suite_with_extends(&outside.display().to_string()),
        );

        let error = load_in(&child, &root, false).unwrap_err().to_string();
        assert!(error.contains("outside the working directory"), "{error}");
    }

    #[test]
    fn an_absolute_extends_inside_the_root_is_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let base = write(dir.path(), "base.yaml", BASE);
        let child = write(
            dir.path(),
            "child.yaml",
            &suite_with_extends(&base.display().to_string()),
        );
        assert!(load_in(&child, dir.path(), false).is_ok());
    }
}
