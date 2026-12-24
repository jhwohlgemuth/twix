//! The CSV file that lookups are saved to, one row at a time.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const HEADER: &str = "account_id,handle,error";

/// The outcome of one lookup. Exactly one of `handle` and `error` is filled in.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Row {
    pub account_id: String,
    pub handle: String,
    pub error: String,
}

impl Row {
    pub fn new(account_id: &str, outcome: &Result<String>) -> Self {
        let (handle, error) = match outcome {
            Ok(handle) => (handle.clone(), String::new()),
            Err(error) => (String::new(), format!("{error:#}")),
        };
        Self {
            account_id: account_id.to_owned(),
            handle,
            error,
        }
    }
}

/// An open results file that new rows are appended to.
///
/// A retried account gets a new row, and its last row is the one that counts.
#[derive(Debug)]
pub struct Results {
    path: PathBuf,
    file: File,
    done: HashSet<String>,
    failed: HashSet<String>,
}

impl Results {
    /// Open the results at `path`, creating the file if needed.
    pub fn open(path: &Path) -> Result<Self> {
        let rows = tidy(path)?;
        let file = OpenOptions::new()
            .append(true)
            .open(path)
            .with_context(|| format!("could not open {}", path.display()))?;
        let (done, failed): (Vec<_>, Vec<_>) =
            rows.into_iter().partition(|row| !row.handle.is_empty());
        Ok(Self {
            path: path.to_owned(),
            file,
            done: done.into_iter().map(|row| row.account_id).collect(),
            failed: failed.into_iter().map(|row| row.account_id).collect(),
        })
    }
    /// The accounts that still need a lookup.
    ///
    /// Accounts that failed before come last. Otherwise a group of deleted accounts
    /// could stop every run at the same place.
    pub fn pending(&self, ids: Vec<String>) -> Vec<String> {
        let (failed, new): (Vec<_>, Vec<_>) = ids
            .into_iter()
            .filter(|id| !self.done.contains(id))
            .partition(|id| self.failed.contains(id));
        [new, failed].concat()
    }
    /// Save one row right away, so that it survives a crash later in the run.
    pub fn append(&mut self, row: &Row) -> Result<()> {
        self.file
            .write_all(&to_csv(std::slice::from_ref(row))?)
            .context("could not save a result")
    }
    /// Remove the rows of earlier attempts.
    pub fn finish(self) -> Result<()> {
        drop(self.file);
        tidy(&self.path).map(drop)
    }
}

/// Keep only the last row of every account, and return those rows.
fn tidy(path: &Path) -> Result<Vec<Row>> {
    let mut seen = HashSet::new();
    let mut rows = read(path)?;
    rows.reverse();
    rows.retain(|row| seen.insert(row.account_id.clone()));
    rows.reverse();
    replace(path, &rows).with_context(|| format!("could not write {}", path.display()))?;
    Ok(rows)
}

/// Read the rows in a results file. A missing or empty file has none.
fn read(path: &Path) -> Result<Vec<Row>> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()))
        }
    };
    if content.is_empty() {
        return Ok(Vec::new());
    }
    if content.lines().next() != Some(HEADER) {
        bail!(
            "{} exists but was not written by twix, choose another --output",
            path.display()
        );
    }
    // An interrupted write can leave half a row at the end, so ignore an unfinished line.
    let complete = &content[..content.rfind('\n').map_or(0, |end| end + 1)];
    csv::Reader::from_reader(complete.as_bytes())
        .deserialize()
        .collect::<Result<_, _>>()
        .with_context(|| format!("could not parse {}", path.display()))
}

/// Replace the file in one step, so that a crash cannot lose the earlier results.
fn replace(path: &Path, rows: &[Row]) -> Result<()> {
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut file = tempfile::Builder::new()
        .prefix(".twix-")
        .tempfile_in(directory)?;
    writeln!(file, "{HEADER}")?;
    file.write_all(&to_csv(rows)?)?;
    #[cfg(unix)]
    {
        // Temporary files are private to the user. Keep the mode of the file that is
        // replaced, or use the common default for a new one.
        use std::os::unix::fs::PermissionsExt;
        let permissions = fs::metadata(path).map_or_else(
            |_| fs::Permissions::from_mode(0o644),
            |data| data.permissions(),
        );
        file.as_file().set_permissions(permissions)?;
    }
    file.persist(path)?;
    Ok(())
}

fn to_csv(rows: &[Row]) -> Result<Vec<u8>> {
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(Vec::new());
    for row in rows {
        writer.serialize(row)?;
    }
    Ok(writer.into_inner()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn resumes_with_failures_last() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("following.csv");
        let failure = Err(anyhow!("timed out, \"maybe\""));

        let mut results = Results::open(&path).unwrap();
        results.append(&Row::new("1", &failure)).unwrap();
        results
            .append(&Row::new("2", &Ok("bob".to_owned())))
            .unwrap();
        drop(results);
        assert_eq!(read(&path).unwrap()[0].error, "timed out, \"maybe\"");

        let mut results = Results::open(&path).unwrap();
        assert_eq!(results.pending(ids(&["1", "2", "3"])), ["3", "1"]);
        results
            .append(&Row::new("1", &Ok("alice".to_owned())))
            .unwrap();
        results.finish().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "account_id,handle,error\n2,bob,\n1,alice,\n"
        );
    }
    #[test]
    fn ignores_an_unfinished_row() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("following.csv");
        fs::write(&path, format!("{HEADER}\n1,alice,\n2,bo")).unwrap();
        let results = Results::open(&path).unwrap();
        assert_eq!(results.pending(ids(&["1", "2"])), ["2"]);
    }
    #[test]
    fn refuses_to_replace_another_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        fs::write(&path, "my notes\n").unwrap();
        assert!(Results::open(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "my notes\n");
    }
}
