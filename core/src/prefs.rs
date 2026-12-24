//! Each paired device's phone settings, kept on the Mac so they survive a
//! cleared browser and can be copied to another device. The Mac stores them
//! as opaque JSON; only the phone app understands their contents.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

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
    /// Files of removed devices that an earlier launch couldn't delete.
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
        if let Some(entries) = dir.as_ref().and_then(|dir| fs::read_dir(dir).ok()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                if store::discarded(&path) {
                    discarded.push(path);
                } else if let Some(file) = store::load::<SettingsFile>(&path)
                    && file.version == 1
                    && path == file_path(dir.as_ref().unwrap(), &file.id)
                {
                    devices.insert(file.id, file.saved);
                }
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

    /// Forget one device's settings. Returns the file to delete.
    pub(crate) fn forget(&mut self, id: &str) -> Option<PathBuf> {
        self.devices.remove(id)?;
        self.dir.as_ref().map(|dir| file_path(dir, id))
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        self.devices.keys().cloned().collect()
    }

    /// The files an earlier launch couldn't delete, to try again.
    pub fn take_discarded(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.discarded)
    }

    /// Forget settings of devices that are no longer paired. Returns the
    /// files to delete.
    pub fn retain(&mut self, paired: &[String]) -> Vec<PathBuf> {
        let stale: Vec<String> = self.devices.keys().filter(|id| !paired.contains(id)).cloned().collect();
        stale.iter().filter_map(|id| self.forget(id)).collect()
    }
}

/// Device IDs come from the phone, so the file name is a hash of the ID
/// rather than the ID itself.
fn file_path(dir: &std::path::Path, id: &str) -> PathBuf {
    let digest = Sha256::digest(id.as_bytes());
    let name: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{name}.json"))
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
        for path in stale.into_iter().chain(store.forget("phone")) {
            fs::remove_file(path).unwrap();
        }
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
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
