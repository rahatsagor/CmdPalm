//! Small JSON files in the app's data directory, written atomically.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// What [`try_load`] found.
pub enum Loaded<T> {
    Missing,
    Found(T),
    /// The file is there but couldn't be read or parsed.
    Unusable,
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    match try_load(path) {
        Loaded::Found(value) => Some(value),
        Loaded::Missing | Loaded::Unusable => None,
    }
}

/// Like [`load`], but tells a missing file from one that couldn't be used.
pub fn try_load<T: DeserializeOwned>(path: &Path) -> Loaded<T> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "could not read file");
            return Loaded::Unusable;
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Loaded::Found(value),
        Err(err) => {
            // serde's message can quote file contents, such as a deck snippet.
            let kind = format!("{:?}", err.classify());
            tracing::error!(path = %path.display(), kind, line = err.line(), column = err.column(), "ignoring corrupt file");
            quarantine(path);
            Loaded::Unusable
        }
    }
}

/// Keep a file that can't be used for inspection instead of overwriting it.
/// The name must not end in `.json`, or loaders that read a whole folder
/// would load and rename it again on every launch.
pub fn quarantine(path: &Path) {
    let _ = fs::rename(path, quarantined(path));
}

/// Where [`quarantine`] keeps the file that was at `path`.
pub fn quarantined(path: &Path) -> PathBuf {
    path.with_extension("json.corrupt")
}

/// Write via a temporary file and rename so a crash never leaves a truncated
/// file. Files are private to the user because they may contain token hashes.
pub fn save<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let mut json = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    json.push(b'\n');
    save_bytes(path, &json)
}

pub fn save_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = temp_path(path);
    let write = || {
        let mut file = open_private(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    };
    // Saves are retried, so a full disk must not collect partial copies.
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Delete the file at `path`. One that is already gone counts as deleted.
pub fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// What [`discard`] leaves in a file it can't delete. No saved JSON, nor a
/// damaged copy of any, starts like this.
const DISCARDED: &[u8] = b"deleted by CmdPalm\n";

/// Delete a file for good. When its folder doesn't allow that, erase what is
/// in it, so that a later launch can tell it from one to keep and finish the
/// job. Returns an error for as long as the file is there.
pub fn discard(path: &Path) -> std::io::Result<()> {
    remove(path).inspect_err(|_| {
        if !discarded(path)
            && let Err(err) = erase(path)
        {
            tracing::error!(%err, "could not erase a file that can't be deleted");
        }
    })
}

/// Whether the file at `path` is one [`discard`] couldn't delete.
pub fn discarded(path: &Path) -> bool {
    let mut start = [0; DISCARDED.len()];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut start)).is_ok() && start == DISCARDED
}

fn erase(path: &Path) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new().write(true).open(path)?;
    file.write_all(DISCARDED)?;
    file.set_len(DISCARDED.len() as u64)?;
    file.sync_all()
}

/// A temporary name no other concurrent save uses, so two writers can never
/// interleave bytes in the same file before renaming it into place.
fn temp_path(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{n}.tmp", std::process::id()));
    path.with_file_name(name)
}

fn open_private(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_deleted_is_erased() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let lock = |locked| {
            let mode = if locked { 0o500 } else { 0o700 };
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode)).unwrap();
        };
        for contents in ["", "short", "{\"longer\": \"than what replaces it\"}"] {
            let path = dir.path().join("value.json");
            fs::write(&path, contents).unwrap();
            assert!(!discarded(&path));
            lock(true);
            assert!(discard(&path).is_err());
            assert!(discard(&path).is_err(), "still there");
            assert!(discarded(&path));
            assert_eq!(fs::read(&path).unwrap(), DISCARDED);
            lock(false);
            discard(&path).unwrap();
            assert!(!path.exists() && !discarded(&path));
        }
    }

    #[test]
    fn round_trips_and_quarantines_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/value.json");
        save(&path, &vec![1, 2, 3]).unwrap();
        assert_eq!(load::<Vec<i32>>(&path), Some(vec![1, 2, 3]));

        fs::write(&path, b"{not json").unwrap();
        assert_eq!(load::<Vec<i32>>(&path), None);
        let backup = dir.path().join("nested/value.json.corrupt");
        assert!(backup.exists());
        assert!(!path.exists());
        assert_eq!(backup.extension().unwrap(), "corrupt", "folder loaders skip the backup");
    }
}
