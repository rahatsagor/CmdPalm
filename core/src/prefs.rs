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

/// Settings by the name of the file they are in. The list of paired devices
/// says which file is whose; see [`crate::auth::TrustStore::settings_key`].
#[derive(Default)]
pub struct DeviceSettings {
    dir: Option<PathBuf>,
    loaded: HashMap<String, SavedSettings>,
}

pub(crate) struct SettingsSave {
    dir: Option<PathBuf>,
    key: String,
    file: SettingsFile,
}

impl SettingsSave {
    pub fn write(&self) -> Result<(), SettingsError> {
        if let Some(dir) = &self.dir {
            store::save(&file_path(dir, &self.key), &self.file).map_err(|err| {
                tracing::error!(%err, "could not save device settings");
                SettingsError::Io
            })?;
        }
        Ok(())
    }
}

impl DeviceSettings {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir, loaded: HashMap::new() }
    }

    /// Load the file called `key`. Returns the device that saved it.
    pub fn load(&mut self, key: &str) -> Option<String> {
        let path = file_path(self.dir.as_ref()?, key);
        if store::discarded(&path) {
            return None;
        }
        let file = store::load::<SettingsFile>(&path).filter(|file| file.version == 1)?;
        self.loaded.insert(key.to_string(), file.saved);
        Some(file.id)
    }

    /// The names of all settings files that can be found.
    pub fn keys_on_disk(&self) -> Vec<String> {
        let files = self.dir.as_deref().map(|dir| own_files(dir).0).unwrap_or_default();
        files.into_iter().filter(|file| file.kind == Kind::Settings).map(|file| file.key).collect()
    }

    pub fn get(&self, key: &str) -> Option<&SavedSettings> {
        self.loaded.get(key)
    }

    /// Keep `saved` for the device `id` in the file called `key`, unless the
    /// Mac already has newer settings. Returns None if nothing would change.
    pub(crate) fn prepare(
        &self,
        key: &str,
        id: &str,
        saved: SavedSettings,
    ) -> Result<Option<SettingsSave>, SettingsError> {
        if !saved.settings.is_object() {
            return Err(SettingsError::NotAnObject);
        }
        let size = serde_json::to_vec(&saved.settings).map(|v| v.len()).unwrap_or(usize::MAX);
        if size > MAX_SETTINGS_BYTES {
            return Err(SettingsError::TooLarge);
        }
        if self.loaded.get(key).is_some_and(|old| old.updated_at > saved.updated_at || *old == saved) {
            return Ok(None);
        }
        let file = SettingsFile { version: 1, id: id.to_string(), saved };
        Ok(Some(SettingsSave { dir: self.dir.clone(), key: key.to_string(), file }))
    }

    pub(crate) fn commit(&mut self, save: SettingsSave) {
        self.loaded.insert(save.key, save.file.saved);
    }

    pub fn retain(&mut self, wanted: impl Fn(&str) -> bool) {
        self.loaded.retain(|key, _| wanted(key));
    }

    pub(crate) fn dir(&self) -> Option<PathBuf> {
        self.dir.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Settings,
    /// Set aside by [`store::quarantine`].
    Damaged,
    /// Left by a save that never finished.
    Temporary,
}

struct OwnFile {
    key: String,
    kind: Kind,
    path: PathBuf,
}

/// Every file in the settings folder that CmdPalm made, and whether that is
/// sure to be all of them.
fn own_files(dir: &Path) -> (Vec<OwnFile>, bool) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => return (Vec::new(), err.kind() == std::io::ErrorKind::NotFound),
    };
    let mut files = Vec::new();
    let mut complete = true;
    for entry in entries {
        let Ok(entry) = entry else {
            complete = false;
            continue;
        };
        if let Some((key, kind)) = entry.file_name().to_str().and_then(parse_name)
            && entry.file_type().is_ok_and(|kind| kind.is_file() || kind.is_symlink())
        {
            files.push(OwnFile { key: key.to_string(), kind, path: entry.path() });
        }
    }
    (files, complete)
}

fn parse_name(name: &str) -> Option<(&str, Kind)> {
    let (settings, kind) = if let Some(target) = store::temp_target(name) {
        (target, Kind::Temporary)
    } else if let Some(target) = name.strip_suffix(".corrupt") {
        (target, Kind::Damaged)
    } else {
        (name, Kind::Settings)
    };
    let key = settings.strip_suffix(".json")?;
    is_key(key).then_some((key, kind))
}

/// Whether `key` is a name CmdPalm gives settings files.
pub(crate) fn is_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Delete every settings file that isn't `wanted`, given its name and a way to
/// find out which device saved it. `gone` are names known to be unwanted, for
/// when the folder can't be listed. Returns whether nothing unwanted is left.
/// Call only while no settings are being saved.
pub(crate) fn clean_up(
    dir: &Path,
    wanted: impl Fn(&str, &dyn Fn() -> Option<String>) -> bool,
    gone: &[String],
) -> bool {
    let (files, complete) = own_files(dir);
    let mut clean = complete;
    for OwnFile { key, kind, path } in files {
        let saved_by = || {
            if kind != Kind::Settings {
                return None;
            }
            let file: SettingsFile = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            Some(file.id)
        };
        let keep = kind != Kind::Temporary && !store::discarded(&path) && wanted(&key, &saved_by);
        clean &= keep || store::discard(&path).is_ok();
    }
    if !complete {
        for path in gone.iter().map(|key| file_path(dir, key)) {
            let _ = store::discard(&store::quarantined(&path));
            let _ = store::discard(&path);
        }
    }
    clean
}

/// A name no other settings file has had.
pub(crate) fn new_key() -> String {
    hex(&rand::random::<[u8; 16]>())
}

/// The name that depends only on the device. Versions up to 1.2.1 used it for
/// the settings file. IDs come from the phone, so it is a hash of the ID.
pub(crate) fn key_of_id(id: &str) -> String {
    hex(&Sha256::digest(id.as_bytes())[..16])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn file_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved(value: serde_json::Value, updated_at: u64) -> SavedSettings {
        SavedSettings { settings: value, updated_at }
    }

    fn set(store: &mut DeviceSettings, key: &str, saved: SavedSettings) -> Result<bool, SettingsError> {
        let Some(save) = store.prepare(key, "phone", saved)? else { return Ok(false) };
        save.write()?;
        store.commit(save);
        Ok(true)
    }

    #[test]
    fn keeps_the_newest_settings_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        let (one, two) = (new_key(), new_key());
        let mut store = DeviceSettings::new(Some(path.clone()));
        assert_eq!(set(&mut store, &one, saved(json!({"theme": "dark"}), 10)), Ok(true));
        assert_eq!(set(&mut store, &one, saved(json!({"theme": "light"}), 5)), Ok(false), "older copies lose");
        assert_eq!(
            set(&mut store, &one, saved(json!({"theme": "dark"}), 10)),
            Ok(false),
            "identical copies are not rewritten"
        );
        assert_eq!(set(&mut store, &two, saved(json!({}), 1)), Ok(true));

        let mut store = DeviceSettings::new(Some(path.clone()));
        assert_eq!(store.load(&one).as_deref(), Some("phone"));
        assert_eq!(store.get(&one).unwrap().settings, json!({"theme": "dark"}));
        assert_eq!(store.load(&new_key()), None);
        assert_eq!(store.keys_on_disk().len(), 2);
        assert!(clean_up(&path, |key, _| key == one, &[]));
        assert_eq!(store.keys_on_disk(), [one]);
    }

    #[test]
    fn cleaning_up_touches_only_files_cmdpalm_made() {
        let dir = tempfile::tempdir().unwrap();
        let key = new_key();
        let ours = [format!("{key}.json"), format!("{key}.json.corrupt"), format!("{key}.json.12.3.tmp")];
        let others = [
            "notes.json".to_string(),
            "notes.json.corrupt".into(),
            "x.json.1.2.tmp".into(),
            format!("{key}.txt"),
            format!("{key}.json.tmp"),
            format!("{key}.json.a.1.tmp"),
            format!("{}.json", key.to_uppercase() + "A"),
        ];
        for name in ours.iter().chain(&others) {
            fs::write(dir.path().join(name), "{").unwrap();
        }
        fs::create_dir(dir.path().join(format!("{}.json", new_key()))).unwrap();
        assert!(clean_up(dir.path(), |_, _| true, &[]));
        assert!(!dir.path().join(&ours[2]).exists(), "no save is running, so it never finished");
        assert!(dir.path().join(&ours[0]).exists() && dir.path().join(&ours[1]).exists());
        assert!(clean_up(dir.path(), |_, _| false, &[]));
        assert!(ours.iter().all(|name| !dir.path().join(name).exists()));
        assert!(others.iter().all(|name| dir.path().join(name).exists()));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), others.len() + 1);
    }

    #[test]
    fn reports_settings_it_could_not_save() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder should be, so nothing can be written there.
        let path = dir.path().join("settings");
        fs::write(&path, b"").unwrap();
        let mut store = DeviceSettings::new(Some(path));
        assert_eq!(set(&mut store, "a", saved(json!({"theme": "dark"}), 1)), Err(SettingsError::Io));
        assert!(store.get("a").is_none(), "settings that would be gone after a restart aren't offered for copying");
    }

    #[test]
    fn rejects_non_objects_and_oversized_settings() {
        let mut store = DeviceSettings::new(None);
        assert_eq!(set(&mut store, "a", saved(json!([1, 2]), 1)), Err(SettingsError::NotAnObject));
        let big = "x".repeat(MAX_SETTINGS_BYTES);
        assert_eq!(set(&mut store, "a", saved(json!({ "k": big }), 1)), Err(SettingsError::TooLarge));
        assert!(store.get("a").is_none());
    }
}
