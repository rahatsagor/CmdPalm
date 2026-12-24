//! Each paired device's phone settings, kept on the Mac so they survive a
//! cleared browser and can be copied to another device. The Mac stores them
//! as opaque JSON; only the phone app understands their contents.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store;

pub const MAX_SETTINGS_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSettings {
    pub settings: serde_json::Value,
    /// Milliseconds since 1970, set by the phone when the user changed something.
    pub updated_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsFile {
    version: u32,
    id: String,
    #[serde(flatten)]
    saved: SavedSettings,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SettingsError {
    #[error("Settings must be an object.")]
    NotAnObject,
    #[error("These settings are too large to keep on the Mac.")]
    TooLarge,
    #[error("The Mac couldn’t save these settings.")]
    Io,
}

#[derive(Default)]
pub struct DeviceSettings {
    dir: Option<PathBuf>,
    devices: HashMap<String, SavedSettings>,
    /// Files with nothing to keep: ones of removed devices that an earlier
    /// launch couldn't delete, and saves that never finished.
    discarded: Vec<PathBuf>,
}

pub(crate) struct SettingsSave {
    dir: Option<PathBuf>,
    id: String,
    saved: SavedSettings,
}

impl SettingsSave {
    pub fn path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| file_path(dir, &self.id))
    }

    pub fn write(&self) -> Result<(), SettingsError> {
        if let Some(dir) = &self.dir {
            let file = SettingsFile { version: 1, id: self.id.clone(), saved: self.saved.clone() };
            store::save(&file_path(dir, &self.id), &file).map_err(|err| {
                tracing::error!(%err, "could not save device settings");
                SettingsError::Io
            })?;
        }
        Ok(())
    }
}

impl DeviceSettings {
    pub fn load(dir: Option<PathBuf>) -> Self {
        let mut devices = HashMap::new();
        let mut discarded = Vec::new();
        let files = dir.as_deref().and_then(|dir| own_files(dir).ok()).unwrap_or_default();
        // The settings themselves first: a damaged file is set aside under a
        // name that a discarded one may have had.
        let (settings, others): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|(_, path)| path.extension().is_some_and(|e| e == "json"));
        for (key, path) in settings {
            if store::discarded(&path) {
                discarded.push(path);
            } else if let Some(file) = store::load::<SettingsFile>(&path)
                && file.version == 1
                && key == file_key(&file.id)
            {
                devices.insert(file.id, file.saved);
            }
        }
        for (_, path) in others {
            if path.extension().is_some_and(|e| e == "tmp") || store::discarded(&path) {
                discarded.push(path);
            }
        }
        Self { dir, devices, discarded }
    }

    pub fn get(&self, id: &str) -> Option<&SavedSettings> {
        self.devices.get(id)
    }

    /// Keep `saved` for `id` unless the Mac already has newer settings.
    /// Returns whether anything changed.
    pub(crate) fn prepare(&self, id: &str, saved: SavedSettings) -> Result<Option<SettingsSave>, SettingsError> {
        if !saved.settings.is_object() {
            return Err(SettingsError::NotAnObject);
        }
        let size = serde_json::to_vec(&saved.settings).map(|v| v.len()).unwrap_or(usize::MAX);
        if size > MAX_SETTINGS_BYTES {
            return Err(SettingsError::TooLarge);
        }
        if self.devices.get(id).is_some_and(|old| old.updated_at > saved.updated_at || *old == saved) {
            return Ok(None);
        }
        Ok(Some(SettingsSave { dir: self.dir.clone(), id: id.to_string(), saved }))
    }

    pub(crate) fn commit(&mut self, save: SettingsSave) {
        self.devices.insert(save.id, save.saved);
    }

    #[cfg(test)]
    pub fn set(&mut self, id: &str, saved: SavedSettings) -> Result<bool, SettingsError> {
        let Some(save) = self.prepare(id, saved)? else { return Ok(false) };
        save.write()?;
        self.commit(save);
        Ok(true)
    }

    /// Forget one device's settings; [`files_of`] has the files to delete.
    pub(crate) fn forget(&mut self, id: &str) {
        self.devices.remove(id);
    }

    pub(crate) fn dir(&self) -> Option<PathBuf> {
        self.dir.clone()
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        self.devices.keys().cloned().collect()
    }

    /// The files found on loading that have nothing to keep.
    pub fn take_discarded(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.discarded)
    }

    /// Forget settings of devices that are no longer paired. Returns those
    /// devices.
    pub fn retain(&mut self, paired: &[String]) -> Vec<String> {
        let stale: Vec<String> = self.devices.keys().filter(|id| !paired.contains(id)).cloned().collect();
        for id in &stale {
            self.forget(id);
        }
        stale
    }
}

/// Every file in the settings folder that CmdPalm made, with the part of its
/// name that says which device it is for. Besides the settings, that is a
/// damaged copy that was set aside or a save that never finished.
fn own_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let entries = match fs::read_dir(dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(key) = name.to_str().and_then(name_key)
            && entry.file_type().is_ok_and(|kind| kind.is_file() || kind.is_symlink())
        {
            files.push((key.to_string(), entry.path()));
        }
    }
    Ok(files)
}

fn name_key(name: &str) -> Option<&str> {
    let settings = store::temp_target(name).or_else(|| name.strip_suffix(".corrupt")).unwrap_or(name);
    let key = settings.strip_suffix(".json")?;
    (key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(key)
}

/// The files kept for one device, damaged copies included. When the folder
/// can't be listed, the ones it could have.
pub(crate) fn files_of(dir: &Path, id: &str) -> Vec<PathBuf> {
    match own_files(dir) {
        Ok(files) => {
            let wanted = file_key(id);
            files.into_iter().filter(|(key, _)| *key == wanted).map(|(_, path)| path).collect()
        }
        Err(_) => {
            let path = file_path(dir, id);
            vec![store::quarantined(&path), path]
        }
    }
}

/// The files kept for any device not in `ids`.
pub(crate) fn files_except(dir: &Path, ids: &[String]) -> std::io::Result<Vec<PathBuf>> {
    let keep: Vec<String> = ids.iter().map(|id| file_key(id)).collect();
    Ok(own_files(dir)?.into_iter().filter(|(key, _)| !keep.contains(key)).map(|(_, path)| path).collect())
}

/// Device IDs come from the phone, so the file name is a hash of the ID
/// rather than the ID itself.
fn file_key(id: &str) -> String {
    Sha256::digest(id.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn file_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}.json", file_key(id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved(value: serde_json::Value, updated_at: u64) -> SavedSettings {
        SavedSettings { settings: value, updated_at }
    }

    #[test]
    fn keeps_the_newest_settings_per_device_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        let mut store = DeviceSettings::load(Some(path.clone()));
        assert_eq!(store.set("phone", saved(json!({"theme": "dark"}), 10)), Ok(true));
        assert_eq!(store.set("phone", saved(json!({"theme": "light"}), 5)), Ok(false), "older copies lose");
        assert_eq!(
            store.set("phone", saved(json!({"theme": "dark"}), 10)),
            Ok(false),
            "identical copies are not rewritten"
        );
        assert_eq!(store.set("tablet", saved(json!({}), 1)), Ok(true));

        let mut store = DeviceSettings::load(Some(path.clone()));
        assert_eq!(store.get("phone").unwrap().settings, json!({"theme": "dark"}));
        let stale = store.retain(&["phone".to_string()]);
        assert!(store.get("tablet").is_none());
        assert_eq!(stale, ["tablet"]);
        store.forget("phone");
        assert!(store.get("phone").is_none());
        assert_eq!(files_except(&path, &["phone".to_string()]).unwrap(), files_of(&path, "tablet"));
        assert_eq!(files_except(&path, &[]).unwrap().len(), 2);
    }

    #[test]
    fn a_newly_damaged_file_is_kept_even_where_a_discarded_one_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_path(dir.path(), "phone");
        let aside = store::quarantined(&path);
        fs::write(&aside, "deleted by CmdPalm\n").unwrap();
        assert!(store::discarded(&aside));
        fs::write(&path, "{damaged").unwrap();
        let mut store = DeviceSettings::load(Some(dir.path().into()));
        assert!(store.take_discarded().is_empty());
        assert_eq!(fs::read_to_string(&aside).unwrap(), "{damaged");
    }

    #[test]
    fn reports_settings_it_could_not_save() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder should be, so nothing can be written there.
        let path = dir.path().join("settings");
        fs::write(&path, b"").unwrap();
        let mut store = DeviceSettings::load(Some(path));
        assert_eq!(store.set("phone", saved(json!({"theme": "dark"}), 1)), Err(SettingsError::Io));
        assert!(store.get("phone").is_none(), "settings that would be gone after a restart aren't offered for copying");
    }

    #[test]
    fn rejects_non_objects_and_oversized_settings() {
        let mut store = DeviceSettings::load(None);
        assert_eq!(store.set("a", saved(json!([1, 2]), 1)), Err(SettingsError::NotAnObject));
        let big = "x".repeat(MAX_SETTINGS_BYTES);
        assert_eq!(store.set("a", saved(json!({ "k": big }), 1)), Err(SettingsError::TooLarge));
        assert!(store.get("a").is_none());
    }
}
