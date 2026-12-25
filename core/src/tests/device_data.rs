//! Runs random sequences of everything that can happen to the data kept for
//! devices, and compares CmdPalm with a simple model of what the person did.
//! After every step this checks who gets in, which settings they get, what is
//! really on disk, and that a warning shows whenever something is unfinished.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::prefs::SavedSettings;

const DEVICES: [&str; 3] = ["phone", "tablet", "watch"];
const PEER: &str = "192.168.1.9";

/// A small repeatable random number generator.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % sides
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len() as u64) as usize]
    }
}

/// One pairing, from the first time until the device is removed.
#[derive(Debug, Clone, Default)]
struct Paired {
    /// Tells pairings of the same device before and after a removal apart.
    generation: u32,
    token: String,
    display: bool,
    /// Every settings value saved, each a unique number.
    marks: BTreeSet<u32>,
    latest: Option<u32>,
    /// Marks only found in a damaged copy, which can't say whose it is.
    damaged: BTreeSet<u32>,
    last_damaged: Option<u32>,
    /// A failure on the way makes it unclear which settings are left.
    uncertain: bool,
    /// CmdPalm couldn't open or find these when it last looked. They must be
    /// left alone, with a warning, until it can.
    hidden: bool,
}

/// What there is, as the list of paired devices has it.
#[derive(Debug, Clone, Default)]
struct Truth {
    paired: BTreeMap<&'static str, Paired>,
    /// A damaged list was set aside, and not everything was removed since.
    recovering: bool,
    /// Devices a damaged list may have named, until they pair again.
    recoverable: BTreeMap<&'static str, Paired>,
    /// Damaged copies nobody can be matched to, kept until Remove All.
    orphans: BTreeSet<u32>,
    /// Settings that may be there or not: older damaged copies, as a file
    /// keeps only its last one, and removed ones that couldn't even be erased
    /// before the list that said so was damaged. Nothing on disk tells those
    /// from ones to keep, so they can come back, though only to their device.
    faded: BTreeSet<u32>,
}

impl Truth {
    fn everyone(&mut self) -> impl Iterator<Item = &mut Paired> {
        self.paired.values_mut().chain(self.recoverable.values_mut())
    }

    /// Damaged copies can't say whose they are once the list is gone.
    fn orphan(&mut self, paired: &mut Paired) {
        paired.marks.retain(|mark| !paired.damaged.contains(mark));
        self.faded.append(&mut paired.damaged);
        if let Some(last) = paired.last_damaged.take() {
            self.faded.remove(&last);
            self.orphans.insert(last);
        }
    }

    fn marks(&self) -> BTreeSet<u32> {
        let everyone = self.paired.values().chain(self.recoverable.values());
        everyone.flat_map(|paired| &paired.marks).chain(&self.orphans).chain(&self.faded).copied().collect()
    }
}

struct Running {
    host: CoreHost,
    shared: Arc<Shared>,
    delegate: Arc<MockDelegate>,
}

struct World {
    data: PathBuf,
    dice: Dice,
    log: Vec<String>,
    running: Option<Running>,
    next: u32,
    /// What the person expects now, and what a restart would go by.
    now: Truth,
    saved: Truth,
    /// The list can't be used on this launch.
    unusable: bool,
    /// The list couldn't be read, so CmdPalm can't know what a failed write
    /// leaves behind, and has to assume the worst.
    unread: bool,
    list_damaged: bool,
    /// Settings that must never be used again, nor stay on disk unmentioned.
    removed: BTreeSet<u32>,
    to_lock: Vec<PathBuf>,
    /// Which device saved each settings value.
    owners: BTreeMap<u32, &'static str>,
    /// When the device says each was changed, which can be long ago.
    times: BTreeMap<u32, u64>,
    tokens: Vec<(&'static str, String)>,
    modes: (u32, u32),
}

const FOREIGN: [&str; 3] = ["settings/notes.json", "settings/notes.json.corrupt", "devices.json.backup.tmp"];

impl World {
    fn new(data: PathBuf, seed: u64) -> Self {
        fs::create_dir_all(data.join("settings")).unwrap();
        for name in FOREIGN {
            fs::write(data.join(name), "{mine").unwrap();
        }
        let mut world = Self {
            data,
            dice: Dice(seed),
            log: Vec::new(),
            running: None,
            next: 0,
            now: Truth::default(),
            saved: Truth::default(),
            unusable: false,
            unread: false,
            list_damaged: false,
            removed: BTreeSet::new(),
            to_lock: Vec::new(),
            owners: BTreeMap::new(),
            times: BTreeMap::new(),
            tokens: Vec::new(),
            modes: (0o700, 0o700),
        };
        world.launch();
        world
    }

    fn host(&self) -> &CoreHost {
        &self.running.as_ref().unwrap().host
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.running.as_ref().unwrap().shared
    }

    fn unique(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    fn issue(&self) -> Option<DeviceDataIssue> {
        let events = self.running.as_ref().unwrap().delegate.events.lock().unwrap();
        events
            .iter()
            .rev()
            .find_map(|e| if let HostEvent::DeviceDataIssueChanged { issue } = e { Some(*issue) } else { None })
            .flatten()
    }

    fn set_modes(&mut self, modes: (u32, u32)) {
        let set = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        set(&self.data, 0o700);
        set(&self.data.join("settings"), modes.1);
        set(&self.data, modes.0);
        self.modes = modes;
    }

    /// Looks at or changes files as if the permissions were fine.
    fn with_access<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let modes = self.modes;
        self.set_modes((0o700, 0o700));
        let locked = self.unlock_files();
        let result = work(self);
        for path in locked.iter().filter(|path| path.exists()) {
            fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        }
        self.set_modes(modes);
        result
    }

    /// Makes single files readable again, and returns those that weren't.
    fn unlock_files(&mut self) -> Vec<PathBuf> {
        let files = fs::read_dir(self.data.join("settings")).unwrap().map(|file| file.unwrap());
        let locked = files.filter(|file| file.metadata().unwrap().permissions().mode() & 0o777 == 0);
        let locked: Vec<_> = locked.map(|file| file.path()).collect();
        for path in &locked {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        locked
    }

    /// What is in settings files that can't be opened one by one.
    fn locked_text(&mut self) -> String {
        let modes = self.modes;
        self.set_modes((0o700, 0o700));
        let locked = self.unlock_files();
        let text = locked.iter().map(|path| fs::read_to_string(path).unwrap()).collect();
        for path in locked {
            fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        }
        self.set_modes(modes);
        text
    }

    /// Locks the file with the latest settings of `id`.
    fn lock_settings(&mut self, id: &'static str) {
        let everyone = self.saved.paired.get(id).or(self.saved.recoverable.get(id));
        let Some(mark) = everyone.and_then(|paired| paired.latest) else { return };
        self.with_access(|world| {
            for file in fs::read_dir(world.data.join("settings")).unwrap().map(Result::unwrap) {
                if fs::read_to_string(file.path()).unwrap().contains(&format!("<{mark}>")) {
                    world.to_lock.push(file.path());
                }
            }
        });
        let modes = self.modes;
        self.set_modes((0o700, 0o700));
        for path in std::mem::take(&mut self.to_lock) {
            fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        }
        self.set_modes(modes);
    }

    /// CmdPalm looked for settings it doesn't know yet, or at a `launch`, for
    /// all of them. What it can't open or find then is hidden.
    fn look(&mut self, launch: bool) {
        let (list, settings) = self.modes;
        let locked = self.locked_text();
        let (open, listed) = (list & settings & 0o100 != 0, list & 0o100 != 0 && settings & 0o500 == 0o500);
        for truth in [&mut self.now, &mut self.saved] {
            let recovering = truth.recovering;
            for paired in truth.everyone() {
                let locked = paired.marks.iter().any(|mark| locked.contains(&format!("<{mark}>")));
                // After a damaged list, only listing the folder finds them all.
                let readable = !locked && if recovering { listed } else { open };
                let nothing = paired.marks.is_empty();
                paired.hidden = (launch || paired.hidden) && !readable && !nothing;
            }
        }
    }

    /// Everything in the files CmdPalm may have made.
    fn on_disk(&mut self) -> String {
        self.with_access(|world| {
            let mut text = String::new();
            for dir in [world.data.clone(), world.data.join("settings")] {
                for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
                    if entry.file_type().unwrap().is_file() {
                        text += &fs::read_to_string(entry.path()).unwrap();
                    }
                }
            }
            text
        })
    }

    fn launch(&mut self) {
        let config = HostConfig { data_dir: self.data.to_string_lossy().into(), ..test_config() };
        let recorder = SharedRecorder::default();
        let sink = recorder.clone();
        let engine = InputEngine::spawn(move || sink, Box::new(|_| {}));
        let delegate = Arc::new(MockDelegate { posted: recorder, ..MockDelegate::default() });
        let shared = Arc::new(Shared::new(config, delegate.clone(), &engine, Box::new(|| true)));
        let host = CoreHost::with_shared(shared.clone(), Some(engine));
        shared.save_trust(); // Reports as starting does, without a server.
        self.running = Some(Running { host, shared, delegate });
    }

    /// Quit or crash, whatever `meanwhile` does to the files, and open again.
    fn restart(&mut self, meanwhile: impl FnOnce(&mut Self)) {
        if self.dice.roll(2) == 0 {
            self.retry(); // Quitting does the same, but the model needs it first.
            self.host().stop();
            self.log.push("  quit".into());
            self.running = None;
        } else {
            self.log.push("  crash".into());
            // Dropping the host saves like quitting does, unless it can't.
            let modes = self.modes;
            self.set_modes((0, 0));
            self.running = None;
            self.set_modes(modes);
        }
        self.forget_unsaved();
        meanwhile(self);

        self.launch();
        self.open_list();
        self.settle();
    }

    /// Memory is gone, so what was saved counts, except that settings are on
    /// disk as soon as they are saved.
    fn forget_unsaved(&mut self) {
        let mut now = std::mem::take(&mut self.now);
        if self.unusable {
            return;
        }
        for saved in self.saved.everyone() {
            let same = |p: &&mut Paired| p.generation == saved.generation;
            match now.everyone().find(same) {
                Some(paired) => {
                    saved.marks = paired.marks.clone();
                    (saved.damaged, saved.last_damaged) = (paired.damaged.clone(), paired.last_damaged);
                    (saved.latest, saved.uncertain) = (paired.latest, paired.uncertain);
                }
                // Its removal wasn't saved, which there was a warning for.
                None => {
                    saved.uncertain = true;
                    saved.last_damaged = None;
                }
            }
        }
        for (id, mut paired) in now.paired {
            if self.saved.everyone().any(|saved| saved.generation == paired.generation) {
                continue;
            }
            // The pairing was never saved. Nobody removed it, though, so its
            // settings are kept if any are being kept.
            if self.saved.recovering {
                self.saved.orphan(&mut paired);
                let known = self.saved.paired.get_mut(id).or(self.saved.recoverable.get_mut(id));
                if let Some(known) = known {
                    known.marks.append(&mut paired.marks);
                    known.uncertain = true;
                } else {
                    self.saved.recoverable.insert(id, Paired { uncertain: true, ..paired });
                }
            } else {
                self.removed.append(&mut paired.marks);
            }
        }
        let kept = self.saved.marks();
        self.removed.retain(|mark| !kept.contains(mark));
    }

    /// What CmdPalm finds when it opens the saved list.
    fn open_list(&mut self) {
        let list = self.modes.0;
        let readable = list & 0o100 != 0;
        self.unusable = self.list_damaged || !readable;
        self.unread = !readable || self.list_damaged && list & 0o200 == 0;
        if self.list_damaged && !self.unread {
            self.list_damaged = false; // Set aside, so the next launch recovers.
        }
        if !self.unusable {
            self.now = self.saved.clone();
        }
        self.look(true);
    }

    /// After anything that saves the list or retries.
    fn settle(&mut self) {
        if !self.unusable && !self.shared().state().trust.unsaved() {
            self.saved = self.now.clone();
            self.unread = false;
            self.list_damaged = false;
        }
    }

    fn retry(&mut self) {
        self.host().retry_unsaved();
        if self.unusable && self.unread {
            self.open_list();
        }
        self.look(false);
        self.settle();
    }

    fn step(&mut self) {
        let id = self.dice.pick(&DEVICES);
        match self.dice.roll(24) {
            0..=3 => self.pair(id),
            4..=7 => self.save(id),
            8..=9 => self.remove(id),
            10 => self.remove_all(),
            11 => self.toggle_display(id),
            12..=14 => {
                let modes = (
                    self.dice.pick(&[0o700, 0o700, 0o700, 0o500, 0o300, 0o000]),
                    self.dice.pick(&[0o700, 0o700, 0o500, 0o300, 0o000]),
                );
                self.log.push(format!("modes {:o} {:o}", modes.0, modes.1));
                self.set_modes(modes);
            }
            15 => {
                self.log.push("retry".into());
                self.retry();
            }
            16 => {
                self.log.push("restart".into());
                self.restart(|_| {});
            }
            17 => {
                self.log.push("restart, list damaged".into());
                self.restart(Self::damage_list);
            }
            18 => {
                self.log.push(format!("restart, settings of {id} damaged"));
                self.restart(|world| world.damage_settings(id));
            }
            19 => {
                self.log.push("restart, a save was interrupted".into());
                self.restart(Self::interrupt_save);
            }
            20 | 21 => {
                self.log.push(format!("restart, settings of {id} can't be opened"));
                self.restart(|world| world.lock_settings(id));
            }
            22 => {
                let mode = self.dice.pick(&[0o000, 0o300, 0o500]);
                self.log.push(format!("restart, only settings blocked, {mode:o}"));
                self.restart(|world| world.set_modes((0o700, mode)));
            }
            _ => {
                self.log.push("files can be opened again".into());
                let modes = self.modes;
                self.set_modes((0o700, 0o700));
                self.unlock_files();
                self.set_modes(modes);
            }
        }
    }

    fn pair(&mut self, id: &'static str) {
        if !self.shared().state().trust.intact() {
            assert!(self.unusable);
            return;
        }
        let info = serde_json::from_value(json!({"id": id, "name": id, "model": "iPhone"})).unwrap();
        let token = self.shared().state().trust.issue(&info, PEER.parse().unwrap());
        self.shared().device_authorized(true);
        self.log.push(format!("pair {id}"));
        self.tokens.push((id, token.clone()));
        let fresh = self.unique();
        let mut paired = self.now.paired.remove(id).or_else(|| self.now.recoverable.remove(id)).unwrap_or_default();
        if paired.generation == 0 {
            paired.generation = fresh;
        }
        (paired.token, paired.display) = (token, false);
        self.now.paired.insert(id, paired);
        self.look(false);
        self.settle();
    }

    /// The settings CmdPalm has for `id` now.
    fn mark_of(&self, id: &str) -> Option<u32> {
        let saved = self.shared().settings_of(id)?;
        saved.settings["mark"].as_str().unwrap().trim_matches(['<', '>']).parse().ok()
    }

    fn save(&mut self, id: &'static str) {
        let mark = self.unique();
        self.owners.insert(mark, id);
        // Now and then from before settings the Mac already has.
        let changed = if self.dice.roll(3) == 0 { self.dice.roll(u64::from(mark)) } else { u64::from(mark) };
        let time = changed * 10_000 + u64::from(mark);
        self.times.insert(mark, time);
        let saved = SavedSettings { settings: json!({"mark": format!("<{mark}>")}), updated_at: time };
        let looks = self.shared().settings_unread(id);
        let before = self.mark_of(id);
        let result = self.shared().save_device_settings(id, saved);
        if looks {
            self.look(false);
            self.settle();
        }
        self.log.push(format!("save {id} <{mark}> at {changed}: {result:?}"));
        let all_open = self.modes == (0o700, 0o700) && self.locked_text().is_empty();
        let Some(paired) = self.now.paired.get_mut(id) else {
            assert_eq!(result, Ok(false), "only paired devices keep settings");
            return;
        };
        assert!(!all_open || result.is_ok(), "nothing is in the way");
        // Its own copy that Remove All couldn't even erase may be back.
        let back = before.filter(|mark| self.now.faded.contains(mark));
        let latest = back.or(paired.latest).map_or(0, |latest| self.times[&latest]);
        if !paired.hidden && !paired.uncertain {
            assert!(result.is_err() || result == Ok(time > latest), "the newest settings win");
        }
        if result == Ok(true) {
            paired.marks.insert(mark);
            if !paired.hidden {
                (paired.latest, paired.uncertain) = (Some(mark), false);
            } else if time > latest {
                // Even newer ones may turn up if it isn't clear what is left.
                paired.latest = Some(mark);
            }
            // On disk at once, whether or not the list is.
            let paired = paired.clone();
            if let Some(saved) = self.saved.everyone().find(|p| p.generation == paired.generation) {
                saved.marks.insert(mark);
            }
        }
    }

    fn remove(&mut self, id: &'static str) {
        self.log.push(format!("remove {id}"));
        self.host().forget_device(id.into());
        if let Some(paired) = self.now.paired.remove(id) {
            self.removed.extend(paired.marks);
            // Goes too if the device had got the settings beside it back.
            for truth in [&mut self.now, &mut self.saved] {
                let (its, others) = truth.orphans.iter().partition(|mark| self.owners[mark] == id);
                truth.orphans = others;
                truth.faded.extend::<BTreeSet<u32>>(its);
            }
        }
        self.settle();
    }

    fn remove_all(&mut self) {
        self.log.push("remove all".into());
        self.host().forget_all_devices();
        if self.unusable {
            // Those on the list that couldn't be read are removed as well.
            self.now = self.saved.clone();
            self.unusable = false;
        }
        self.removed.append(&mut self.now.marks());
        self.now = Truth::default();
        self.saved.faded.append(&mut self.saved.orphans);
        // With no list left, and no damaged one, nothing is left to undo it.
        let gone = self.with_access(|world| {
            let damaged = fs::read_to_string(world.data.join("devices.json.corrupt"));
            !world.data.join("devices.json").exists() && damaged.is_ok_and(|text| !text.contains("version"))
        });
        if gone {
            self.saved = Truth::default();
        }
        self.settle();
    }

    fn toggle_display(&mut self, id: &'static str) {
        if let Some(paired) = self.now.paired.get_mut(id) {
            paired.display = !paired.display;
            let allowed = paired.display;
            self.log.push(format!("display {id} {allowed}"));
            self.host().set_display_allowed(id.into(), allowed);
            self.settle();
        }
    }

    fn damage_list(&mut self) {
        let damaged = self.with_access(|world| {
            let path = world.data.join("devices.json");
            let Ok(text) = fs::read_to_string(&path) else { return false };
            fs::write(path, &text[..text.len() / 2]).unwrap();
            true
        });
        if !damaged || self.list_damaged {
            return;
        }
        self.list_damaged = true;
        // The list was the record of what had been removed. What couldn't
        // even be erased by now can't be told from what to keep.
        let disk = self.on_disk();
        let on_disk = |mark: &u32| disk.contains(&format!("<{mark}>"));
        self.saved.faded.extend(self.removed.iter().copied().filter(on_disk));
        self.removed.retain(|mark| !on_disk(mark));
        self.saved.recovering = true;
        for (id, mut paired) in std::mem::take(&mut self.saved.paired) {
            if let Some(mut earlier) = self.saved.recoverable.remove(id) {
                paired.marks.append(&mut earlier.marks);
                paired.uncertain = true;
            }
            self.saved.orphan(&mut paired);
            self.saved.recoverable.insert(id, paired);
        }
    }

    fn damage_settings(&mut self, id: &'static str) {
        let Some(mark) = self.saved.paired.get(id).and_then(|paired| paired.latest) else { return };
        let needle = format!("<{mark}>");
        let found = self.with_access(|world| {
            let mut found = false;
            for entry in fs::read_dir(world.data.join("settings")).unwrap().map(Result::unwrap) {
                let text = fs::read_to_string(entry.path()).unwrap();
                if text.contains(&needle) && entry.path().extension().unwrap() == "json" {
                    fs::write(entry.path(), &text[..text.len() - 3]).unwrap();
                    found = true;
                }
            }
            found
        });
        if !found {
            return;
        }
        let paired = self.saved.paired.get_mut(id).unwrap();
        paired.latest = None;
        paired.uncertain = true;
        paired.damaged.insert(mark);
        paired.last_damaged = Some(mark);
    }

    fn interrupt_save(&mut self) {
        let mark = self.unique();
        self.removed.insert(mark);
        let id = self.dice.pick(&DEVICES);
        self.with_access(|world| {
            let name = format!("{}.json.99.{mark}.tmp", crate::prefs::key_of_id(id));
            fs::write(world.data.join("settings").join(name), format!("{{\"<{mark}>")).unwrap();
            fs::write(world.data.join(format!("devices.json.99.{mark}.tmp")), format!("{{\"<{mark}>")).unwrap();
        });
    }

    fn check(&mut self) {
        let issue = self.issue();
        let trust_unsaved = self.shared().state().trust.unsaved();
        for (id, token) in self.tokens.clone() {
            let info = serde_json::from_value(json!({"id": id, "name": id, "model": "iPhone"})).unwrap();
            let accepted = self.shared().state().trust.verify(&info, &token, PEER.parse().unwrap()).is_some();
            assert_eq!(accepted, self.now.paired.get(id).is_some_and(|p| p.token == token), "{id} gets in");
        }
        for id in DEVICES {
            let allowed = self.shared().state().trust.display_allowed(id);
            assert_eq!(allowed, self.now.paired.get(id).is_some_and(|p| p.display), "{id} sees the screen");
            let mark = self.mark_of(id);
            assert!(mark.is_none_or(|mark| self.owners[&mark] == id), "{id} got settings of another device");
            match self.now.paired.get(id) {
                None => assert_eq!(mark, None, "{id} isn't paired"),
                Some(_) if mark.is_some_and(|mark| self.now.faded.contains(&mark)) => {}
                Some(paired) if paired.uncertain || paired.hidden => {
                    assert!(mark.is_none_or(|mark| paired.marks.contains(&mark)), "{id} got {mark:?}");
                }
                Some(paired) => assert_eq!(mark, paired.latest, "settings of {id}"),
            }
        }

        // Settings that can't be opened or found need a warning too.
        let all_open = self.modes == (0o700, 0o700) && self.locked_text().is_empty();
        if !self.unusable && !all_open {
            let hidden = self.now.everyone().any(|paired| paired.hidden);
            assert!(!hidden || issue.is_some(), "settings are out of reach without a warning");
        }

        // Access that would come back needs a warning, and nothing else does.
        if !self.unusable {
            let comes_back = self.saved.paired.iter().any(|(id, saved)| {
                !self.now.paired.get(id).is_some_and(|p| p.token == saved.token && (p.display || !saved.display))
            });
            let warned = issue == Some(DeviceDataIssue::NotSaved);
            assert_eq!(warned, trust_unsaved && (comes_back || self.unread), "a restart brings access back");
        }

        let disk = self.on_disk();
        let has = |mark: &u32| disk.contains(&format!("<{mark}>"));
        if issue.is_none() {
            let left: Vec<_> = self.removed.iter().filter(|mark| has(mark)).collect();
            assert!(left.is_empty(), "removed settings are still there without a warning: {left:?}");
        }
        for paired in self.now.paired.values().chain(self.now.recoverable.values()).filter(|p| !p.uncertain) {
            assert!(paired.latest.iter().all(has), "lost settings nobody removed: {paired:?}");
        }
        assert!(self.now.orphans.iter().all(has), "lost a damaged copy nobody removed");
        for name in FOREIGN {
            let text = self.with_access(|world| fs::read_to_string(world.data.join(name)).unwrap());
            assert_eq!(text, "{mine", "{name} isn't CmdPalm's");
        }
    }

    /// With the permissions fixed, one retry must finish everything.
    fn heal(&mut self) {
        self.set_modes((0o700, 0o700));
        self.unlock_files();
        self.log.push("heal".into());
        self.retry();
        assert_eq!(self.issue(), None);
        self.check();
    }
}

fn run(seed: u64, steps: usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::new(dir.path().join("data"), seed);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for step in 0..steps {
            world.step();
            world.check();
            if step % 12 == 11 {
                world.heal();
            }
        }
        world.heal();
        world.remove_all();
        world.check();
        assert!(!world.host().has_device_data());
        let settings = fs::read_dir(world.data.join("settings")).unwrap().count();
        assert_eq!(settings, 2, "only files that aren't CmdPalm's are left");
    }));
    world.set_modes((0o700, 0o700));
    if let Err(panic) = result {
        eprintln!("seed {seed}:\n{}", world.log.join("\n"));
        std::panic::resume_unwind(panic);
    }
}

/// `CMDPALM_DEVICE_DATA_RUNS` tries more sequences than the usual few.
#[test]
fn device_data_survives_any_sequence_of_failures() {
    let runs = std::env::var("CMDPALM_DEVICE_DATA_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(64);
    let first = std::env::var("CMDPALM_DEVICE_DATA_SEED").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let next = std::sync::atomic::AtomicU64::new(first);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= first + runs {
                        break;
                    }
                    run(seed, 48);
                }
            });
        }
    });
}
