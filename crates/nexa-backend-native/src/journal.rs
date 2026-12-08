//! A journal of package-manager changes, so an interrupted run is discoverable afterwards.
//!
//! A package manager cannot be asked "did the change you were killed in the middle of finish?".
//! Debian's dpkg does record it, and dnf and zypper have their own histories, but that is a
//! per-manager accident, not a contract. What Nexa can do without any help is write down, before
//! it starts, exactly what it is about to run, and remove that note when the manager exits
//! successfully. An entry that survives is one the user should look at.
//!
//! Two properties are deliberate:
//!
//! - **The journal never claims an outcome it did not observe.** An entry says what was *started*.
//!   Whether the packages ended up installed is a question for `nexa verify`, which asks the
//!   manager; guessing from a missing exit status would be exactly the sort of confident lie this
//!   milestone is trying to remove.
//! - **Writing the journal cannot make a change fail.** It is an aid, not a lock: if the directory
//!   is unwritable the change proceeds and the journal records nothing. Refusing to install a
//!   package because a bookkeeping file could not be written would be worse than losing the note.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use nexa_platform::BackendId;

/// One recorded attempt to change the system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Stable identifier: the process id and the moment it started.
    pub id: String,
    /// Which backend was driven.
    pub backend: BackendId,
    /// The program that was run.
    pub program: String,
    /// Its arguments, verbatim.
    pub args: Vec<String>,
    /// The packages the user asked about.
    pub packages: Vec<String>,
    /// Whether the run was a plan (in which case nothing changed and the entry is not a warning).
    pub dry_run: bool,
    /// Unix seconds when the run started.
    pub started_at: u64,
}

impl Entry {
    /// A human sentence for `nexa doctor` and the CLI's interruption warning.
    #[must_use]
    pub fn describe(&self) -> String {
        let what = if self.dry_run { "a plan" } else { "a change" };
        format!(
            "{} was interrupted while running {} on {what} for {}",
            self.id,
            self.program,
            if self.packages.is_empty() {
                "no named package".to_string()
            } else {
                self.packages.join(", ")
            }
        )
    }
}

/// The journal directory.
#[derive(Debug, Clone)]
pub struct Journal {
    dir: PathBuf,
}

impl Journal {
    /// A journal rooted at `dir`. The directory is created on first write, not here.
    #[must_use]
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The directory in use.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Record an attempt to run `program`.
    ///
    /// Returns the identifier to pass to [`Journal::finish`], or `None` when the note could not be
    /// written — in which case the caller proceeds without one, which is the documented behaviour.
    #[must_use]
    pub fn begin(
        &self,
        backend: BackendId,
        program: &str,
        args: &[String],
        packages: &[String],
        dry_run: bool,
    ) -> Option<String> {
        if self.dir.exists() && !self.dir.is_dir() {
            // A file where the journal belongs: obeying it would mean failing a change over a
            // bookkeeping path, so it is skipped instead.
            return None;
        }
        std::fs::create_dir_all(&self.dir).ok()?;
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        // The counter is not decoration: two changes started in the same second by the same process
        // would otherwise produce the same name, and the second would silently replace the first.
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let id = format!("{}-{started_at}-{sequence}", std::process::id());
        let entry = Entry {
            id: id.clone(),
            backend,
            program: program.to_string(),
            args: args.to_vec(),
            packages: packages.to_vec(),
            dry_run,
            started_at,
        };
        let text = serde_json::to_vec_pretty(&entry).ok()?;
        atomic_write(&self.dir.join(format!("{id}.json")), &text).ok()?;
        Some(id)
    }

    /// Remove the note for a run that finished, whatever its exit status.
    ///
    /// A failed change is not an interrupted one: the manager reported what went wrong, and
    /// keeping the note would make the next `nexa doctor` claim an interruption that did not
    /// happen.
    pub fn finish(&self, id: &str) {
        let _ = std::fs::remove_file(self.dir.join(format!("{id}.json")));
    }

    /// Entries that were started and never finished, oldest first.
    ///
    /// An unreadable entry is reported as a problem rather than skipped: a corrupt journal is a
    /// fact about this machine, and hiding it would make the report look cleaner than the truth.
    #[must_use]
    pub fn pending(&self) -> (Vec<Entry>, Vec<String>) {
        let mut entries = Vec::new();
        let mut problems = Vec::new();
        let Ok(read_dir) = std::fs::read_dir(&self.dir) else {
            return (entries, problems);
        };
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                continue;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str::<Entry>(&text) {
                    Ok(entry) => entries.push(entry),
                    Err(error) => problems.push(format!(
                        "{} is not a readable journal entry ({error})",
                        path.display()
                    )),
                },
                Err(error) => problems.push(format!("cannot read {}: {error}", path.display())),
            }
        }
        entries.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        (entries, problems)
    }

    /// Forgive one entry by id. Returns whether it existed.
    pub fn forget(&self, id: &str) -> bool {
        // Reject anything that is not a plain `<id>.json` name: the argument comes from a command
        // line, and a path separator in it would turn "forget this note" into "delete this file".
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return false;
        }
        std::fs::remove_file(self.dir.join(format!("{id}.json"))).is_ok()
    }
}

/// Write `bytes` to `path` through a sibling temporary file and a rename.
///
/// A journal entry that was half-written when the machine lost power would be worse than no entry:
/// it would be reported as corrupt on every subsequent run.
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("entry.json");
    let staging = parent.join(format!(".{name}.tmp"));
    std::fs::write(&staging, bytes)?;
    std::fs::rename(&staging, path)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn journal() -> (tempfile::TempDir, Journal) {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::at(dir.path().join("journal"));
        (dir, journal)
    }

    #[test]
    fn a_finished_run_leaves_nothing_behind() {
        let (_dir, journal) = journal();
        let id = journal
            .begin(
                BackendId::Apt,
                "apt-get",
                &["install".into()],
                &["bash".into()],
                false,
            )
            .expect("journal entry");
        assert_eq!(journal.pending().0.len(), 1);
        journal.finish(&id);
        assert!(journal.pending().0.is_empty());
    }

    #[test]
    fn an_unfinished_run_is_reported_with_what_it_was_doing() {
        let (_dir, journal) = journal();
        journal
            .begin(
                BackendId::Dnf,
                "dnf",
                &["install".into(), "-y".into()],
                &["firefox".into()],
                false,
            )
            .expect("journal entry");
        let (entries, problems) = journal.pending();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(entries.len(), 1);
        let entry = entries.first().unwrap();
        assert_eq!(entry.backend, BackendId::Dnf);
        assert_eq!(entry.args, vec!["install".to_string(), "-y".to_string()]);
        assert!(entry.describe().contains("firefox"), "{}", entry.describe());
        // It says what was started, never what it achieved.
        assert!(!entry.describe().contains("installed"));
    }

    #[test]
    fn a_plan_is_recorded_as_a_plan() {
        let (_dir, journal) = journal();
        journal
            .begin(BackendId::Pacman, "pacman", &[], &["vim".into()], true)
            .unwrap();
        let entry = journal.pending().0.into_iter().next().unwrap();
        assert!(entry.dry_run);
        assert!(entry.describe().contains("a plan"), "{}", entry.describe());
    }

    #[test]
    fn a_corrupt_entry_is_a_problem_not_a_silent_skip() {
        let (_dir, journal) = journal();
        std::fs::create_dir_all(journal.dir()).unwrap();
        std::fs::write(journal.dir().join("broken.json"), "{ not json").unwrap();
        let (entries, problems) = journal.pending();
        assert!(entries.is_empty());
        assert_eq!(problems.len(), 1);
        assert!(
            problems.first().is_some_and(|p| p.contains("broken.json")),
            "{problems:?}"
        );
    }

    #[test]
    fn forgetting_refuses_a_name_that_is_a_path() {
        let (dir, journal) = journal();
        let victim = dir.path().join("important");
        std::fs::write(&victim, "keep me").unwrap();
        assert!(!journal.forget("../important"));
        assert!(!journal.forget(""));
        assert!(!journal.forget("a/b"));
        assert!(victim.exists());
    }

    #[test]
    fn an_unwritable_journal_directory_is_not_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        // A regular file where the directory should be: `begin` must decline rather than panic or
        // insist, because the change itself is the user's request and the note is only an aid.
        let blocked = dir.path().join("journal");
        std::fs::write(&blocked, "not a directory").unwrap();
        let journal = Journal::at(&blocked);
        assert_eq!(
            journal.begin(BackendId::Apt, "apt-get", &[], &[], false),
            None
        );
        let (entries, problems) = journal.pending();
        assert!(entries.is_empty());
        assert!(problems.is_empty());
    }

    #[test]
    fn entries_are_ordered_by_when_they_started() {
        let (_dir, journal) = journal();
        // Three in the same second is the case that matters: the ids must still be distinct.
        for _ in 0..3 {
            journal
                .begin(BackendId::Apk, "apk", &[], &["curl".into()], false)
                .expect("journal entry");
        }
        let (entries, _) = journal.pending();
        assert_eq!(entries.len(), 3);
        let mut sorted = entries.clone();
        sorted.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        assert_eq!(entries, sorted);
    }
}
