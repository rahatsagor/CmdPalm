//! Each paired device's phone settings, kept on the Mac so they survive a
//! cleared browser and can be copied to another device. The Mac stores them
//! as opaque JSON; only the phone app understands their contents.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::{self, Loaded};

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
    #[error("The Mac can’t open the settings it already has for this device, so it didn’t replace them.")]
    Unread,
}

/// What is known about a settings file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stored {
    /// It couldn't be opened, so there may be settings in it.
    Unread,
    None,
    Found {
        id: String,
        saved: SavedSettings,
    },
}

/// Settings by the name of the file they are in. The list of paired devices
/// says which file is whose; see [`crate::auth::TrustStore::settings_key`].
#[derive(Default)]
pub struct DeviceSettings {
    dir: Option<PathBuf>,
    files: HashMap<String, Stored>,
}

pub(crate) struct SettingsSave {
    dir: Option<PathBuf>,
    key: String,
    file: SettingsFile,
}

impl SettingsSave {
    /// Delete what a failed save left. Returns whether nothing is.
    pub fn discard_unfinished(&self) -> bool {
        self.dir.as_ref().is_none_or(|dir| store::discard_unfinished_saves(&file_path(dir, &self.key)))
    }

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
        Self { dir, files: HashMap::new() }
    }

    pub(crate) fn set(&mut self, key: String, stored: Stored) {
        self.files.insert(key, stored);
    }

    /// Whether the file called `key` was read, or is known not to be there.
    pub fn known(&self, key: &str) -> bool {
        self.files.get(key).is_some_and(|stored| *stored != Stored::Unread)
    }

    /// Whether some file couldn't be read.
    pub fn unread(&self) -> bool {
        self.files.values().any(|stored| *stored == Stored::Unread)
    }

    pub fn get(&self, key: &str) -> Option<&SavedSettings> {
        match self.files.get(key)? {
            Stored::Found { saved, .. } => Some(saved),
            Stored::Unread | Stored::None => None,
        }
    }

    /// The device, file name and time of all settings, newest first.
    pub fn found(&self) -> Vec<(String, String, u64)> {
        let mut found: Vec<_> = self
            .files
            .iter()
            .filter_map(|(key, stored)| match stored {
                Stored::Found { id, saved } => Some((id.clone(), key.clone(), saved.updated_at)),
                Stored::Unread | Stored::None => None,
            })
            .collect();
        found.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        found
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
        if !self.known(key) {
            return Err(SettingsError::Unread);
        }
        if self.get(key).is_some_and(|old| old.updated_at > saved.updated_at || *old == saved) {
            return Ok(None);
        }
        let file = SettingsFile { version: 1, id: id.to_string(), saved };
        Ok(Some(SettingsSave { dir: self.dir.clone(), key: key.to_string(), file }))
    }

    pub(crate) fn commit(&mut self, save: SettingsSave) {
        self.files.insert(save.key, Stored::Found { id: save.file.id, saved: save.file.saved });
    }

    pub fn retain(&mut self, wanted: impl Fn(&str) -> bool) {
        self.files.retain(|key, _| wanted(key));
    }

    pub(crate) fn dir(&self) -> Option<PathBuf> {
        self.dir.clone()
    }
}

/// Read the file called `key`. A damaged one is set aside, and counts as
/// unread for as long as that isn't possible, so nothing replaces it.
pub(crate) fn read(dir: Option<&Path>, key: &str) -> Stored {
    let Some(path) = dir.map(|dir| file_path(dir, key)) else { return Stored::None };
    if store::discarded(&path) {
        return Stored::None;
    }
    match store::try_load::<SettingsFile>(&path) {
        Loaded::Found(file) if file.version == 1 => Stored::Found { id: file.id, saved: file.saved },
        Loaded::Missing => Stored::None,
        Loaded::Unusable if matches!(path.try_exists(), Ok(false)) => Stored::None,
        Loaded::Found(_) | Loaded::Unusable => Stored::Unread,
    }
}

/// The names of all settings files that can be found.
pub(crate) fn keys_on_disk(dir: &Path) -> Vec<String> {
    let files = own_files(dir).0.into_iter();
    files.filter(|file| file.kind == Kind::Settings).map(|file| file.key).collect()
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
        if !store.known(key) {
            store.set(key.to_string(), read(store.dir.as_deref(), key));
        }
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

        let found = Stored::Found { id: "phone".into(), saved: saved(json!({"theme": "dark"}), 10) };
        assert_eq!(read(Some(&path), &one), found);
        assert_eq!(read(Some(&path), &new_key()), Stored::None);
        assert_eq!(keys_on_disk(&path).len(), 2);
        assert!(clean_up(&path, |key, _| key == one, &[]));
        assert_eq!(keys_on_disk(&path), [one]);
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
        store.set("a".into(), Stored::None);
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
