//! MIDI output ports belong to the workstation, across sessions: the native port each label was
//! bound to, the MIDI Beat Clock routing with each port's calibration, and the delay-compensation
//! choices. Which port and channel a track plays to is in the session
//! (`soundcraft_model::MidiOutput`, the `track.midi_output` command).
//!
//! The settings are kept with the window's preferences (the `midi_sync` entry of `ui.json` in the
//! settings folder). The window applies `setup.midi_beat_clock` to its own copy; without a window
//! (`soundcraft-cli run`, a headless MCP session) the engine applies the same patch here and saves
//! it in that entry ([`command`]), so the next window opens with it.
use crate::cmd::bad;
use crate::{Engine, EngineError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_model::Session;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MidiSyncPort {
    pub enabled: bool,
    pub offset_samples: i64,
}

/// Setup › Preferences › MIDI › Delay Compensation for External Devices: which external MIDI
/// outputs are delayed by the audio output latency and the mixer's plug-in delay, so they sound
/// with the audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Compensation {
    pub beat_clock: bool,
    pub mtc: bool,
    /// MIDI and instrument tracks' external output.
    pub notes: bool,
}

impl Default for Compensation {
    fn default() -> Self {
        Self { beat_clock: true, mtc: true, notes: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSync {
    pub enabled: bool,
    pub ports: BTreeMap<String, MidiSyncPort>,
    /// Saved device IDs keep same-name occurrence labels stable across restart and unplug.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub port_ids: BTreeMap<String, String>,
    pub compensation: Compensation,
    /// Routing was configured here or imported from a project. An empty route list then
    /// means the user cleared it, so an old project must not enable Beat Clock again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub configured: bool,
}

pub const MAX_SYNC_PORTS: usize = 256;

pub fn valid_saved_offset(samples: i64) -> bool {
    samples.unsigned_abs() <= 10_000_000
}

pub fn valid_port(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 1024
}

impl MidiSync {
    pub fn bind_configured(&mut self, available: BTreeMap<String, String>, mtc: Option<&str>) {
        for (label, id) in available {
            if (self.ports.contains_key(&label) || mtc == Some(label.as_str())) && valid_port(&id) {
                self.port_ids.entry(label).or_insert(id);
            }
        }
    }

    /// Remember the native port behind each label Beat Clock, MIDI Time Code or a track uses, the
    /// first time it opens and when its device came back under a new native ID (see
    /// `soundcraft_playback` port assignment), and the labels the output worker bound beside it
    /// for other ports of the same name ("DIN (2)" beside "DIN"): saved too, a twin never takes
    /// the label of an unplugged port after a restart. A label already saved that nothing uses
    /// is left as it is. When few entries are left, the same-name labels beside a used one are
    /// saved first, then the labels in use, then the others: a saved twin is what keeps a used
    /// label from moving to that twin (its port still gets the label by name when it is listed),
    /// and the others cannot take the last free entries.
    pub fn bind_used(&mut self, available: BTreeMap<String, String>, used: &BTreeSet<String>, mtc: Option<&str>) {
        let in_use = |label: &str| used.contains(label) || self.ports.contains_key(label) || mtc == Some(label);
        let names: BTreeSet<_> = used.iter().map(String::as_str).chain(self.ports.keys().map(String::as_str)).chain(mtc).map(port_name).collect();
        let (in_use_now, rest): (Vec<_>, Vec<_>) = available.into_iter().partition(|(label, _)| in_use(label));
        let (twins, beside): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(label, _)| names.contains(port_name(label)));
        for (label, id) in twins.into_iter().chain(in_use_now).chain(beside) {
            let room = self.port_ids.contains_key(&label) || self.port_ids.len() < MAX_SYNC_PORTS;
            if !valid_port(&id) || !room {
                continue;
            }
            if used.contains(&label) || self.ports.contains_key(&label) || mtc == Some(label.as_str()) {
                self.port_ids.insert(label, id);
            } else {
                self.port_ids.entry(label).or_insert(id);
            }
        }
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.ports.len() > MAX_SYNC_PORTS || self.ports.iter().any(|(k, v)| !valid_port(k) || !valid_saved_offset(v.offset_samples)) {
            return Err("Invalid MIDI sync port name, count or sample offset".into());
        }
        Ok(())
    }
}

/// The port name a selection label numbers: "DIN" for "DIN (2)", the label itself otherwise.
pub fn port_name(label: &str) -> &str {
    label
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(_, n)| n.parse::<usize>().is_ok_and(|n| n >= 2))
        .map_or(label, |(name, _)| name)
}
impl MidiSync {
    /// These settings with the `setup.midi_beat_clock` patch `args` applied. `used`: the ports the
    /// session's MIDI and instrument tracks play to, whose bindings stay, as the MIDI Time Code
    /// port's (`mtc`). `limit`: the largest port offset, in samples at the session rate (±250 ms).
    /// `available`: the native ports now listed, read only when a destination has no saved
    /// binding (`None`: not known).
    pub fn patched(
        &self,
        args: &Value,
        used: &BTreeSet<String>,
        mtc: Option<&str>,
        limit: i64,
        available: impl FnOnce(&BTreeMap<String, String>) -> Option<BTreeMap<String, String>>,
    ) -> std::result::Result<MidiSync, String> {
        let mut next = self.clone();
        let args = args.as_object().ok_or("Expected MIDI sync settings")?;
        if args.keys().any(|k| !matches!(k.as_str(), "enabled" | "ports" | "destination" | "offset" | "compensation" | "port_ids")) {
            return Err("Unknown MIDI sync setting".into());
        }
        if let Some(v) = args.get("enabled") {
            next.enabled = v.as_bool().ok_or("enabled must be a boolean")?;
        }
        if let Some(v) = args.get("ports") {
            let destinations: BTreeMap<String, Option<MidiSyncPort>> = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
            // Beat Clock routing can change independently of another protocol's calibration.
            for port in next.ports.values_mut() {
                port.enabled = false;
            }
            for (name, port) in destinations {
                if !valid_port(&name) {
                    return Err("Invalid MIDI sync port name, count or sample offset".into());
                }
                if let Some(port) = port {
                    next.ports.insert(name, port);
                } else {
                    next.ports.remove(&name);
                }
            }
        }
        if let Some(v) = args.get("compensation") {
            next.compensation = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
        }
        // Older clients configure one destination. Retain each other port's calibration.
        if let Some(v) = args.get("destination") {
            let name = v.as_str().ok_or("destination must be a string")?;
            for port in next.ports.values_mut() {
                port.enabled = false;
            }
            if !name.is_empty() {
                next.ports.entry(name.to_owned()).or_default().enabled = true;
            }
        }
        if let Some(v) = args.get("offset") {
            let mut enabled = next.ports.values_mut().filter(|p| p.enabled);
            let port = enabled.next().ok_or("Choose a MIDI output")?;
            if enabled.next().is_some() {
                return Err("Choose a single MIDI output for this offset".into());
            }
            port.offset_samples = v.as_i64().ok_or("offset must be an integer sample count")?;
        }
        if args.contains_key("ports") || args.contains_key("destination") {
            next.ports.retain(|_, port| port.enabled || port.offset_samples != 0);
        }
        next.validate()?;
        if let Some(value) = args.get("port_ids") {
            let ids: BTreeMap<String, String> = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            if ids.len() - usize::from(mtc.is_some_and(|port| ids.contains_key(port))) > MAX_SYNC_PORTS
                || ids.iter().any(|(name, id)| !valid_port(name) || !valid_port(id))
            {
                return Err("Invalid MIDI output binding".into());
            }
            next.bind_configured(ids, mtc);
        } else if (args.contains_key("ports") || args.contains_key("destination"))
            && next.ports.keys().any(|label| !next.port_ids.contains_key(label))
            && let Some(available) = available(&next.port_ids)
        {
            next.bind_configured(available, mtc);
        }
        // A label stays bound while Beat Clock or MIDI Time Code is configured for it or a track
        // plays to it.
        next.port_ids.retain(|name, _| next.ports.contains_key(name) || used.contains(name) || mtc == Some(name.as_str()));
        if next.ports.iter().any(|(name, port)| {
            port.offset_samples.unsigned_abs() > limit as u64
                && self.ports.get(name).map(|previous| previous.offset_samples) != Some(port.offset_samples)
        }) {
            return Err("MIDI port calibration must be within 250 ms at the session sample rate".into());
        }
        next.configured |= !args.is_empty();
        Ok(next)
    }

    /// The reply of `setup.midi_beat_clock`: the settings, and the first destination with its
    /// offset for clients that configure one.
    pub fn reply(&self) -> Value {
        let first = self.ports.iter().find(|(_, p)| p.enabled);
        json!({"enabled": self.enabled, "ports": self.ports, "compensation": self.compensation,
               "destination": first.map(|(name, _)| name), "offset": first.map_or(0, |(_, p)| p.offset_samples)})
    }

    /// Take in the Beat Clock destination an older version saved in `session`, once per session
    /// opened: a port with no saved calibration gets its offset, and it gets the clock only when
    /// nothing was configured here yet.
    pub fn import_legacy(&mut self, session: &Session) {
        let legacy = soundcraft_model::MidiBeatClock::from_session(session);
        if let Some(name) = legacy.destination.filter(|s| valid_port(s))
            && !self.ports.contains_key(name)
            && self.ports.len() < MAX_SYNC_PORTS
        {
            let first = self.ports.is_empty() && !self.configured;
            self.ports.insert(name.into(), MidiSyncPort { enabled: first && legacy.enabled, offset_samples: legacy.offset });
            if first {
                self.enabled = legacy.enabled;
            }
            self.configured = true;
        }
    }
}

/// The MIDI output ports the active MIDI and instrument tracks of `session` play to.
pub fn ports_in_use(session: &Session) -> BTreeSet<String> {
    soundcraft_model::MidiOutput::all(&session.edit)
        .filter(|(id, _)| session.track(*id).is_some_and(|t| t.kind.is_midi() && !t.inactive))
        .map(|(_, out)| out.device.to_string())
        .collect()
}

/// The window's preferences file in the settings folder, which keeps these settings.
const PREFS: &str = "ui.json";
/// The entry of [`PREFS`] that holds them.
const ENTRY: &str = "midi_sync";
/// The entry of [`PREFS`] that names the port the window sends MIDI Time Code to.
const MTC_PORT: &str = "mtc_output_port";
/// The largest preferences file read, as the window reads it.
const PREFS_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The preferences file of the settings folder `dir` as a JSON object: empty when there is none.
fn read_prefs(dir: &Path) -> Result<serde_json::Map<String, Value>> {
    let file = dir.join(PREFS);
    if !matches!(crate::io::file_stamp(&file), Ok(Some(_))) {
        return Ok(serde_json::Map::new());
    }
    let bytes = crate::io::read_file_capped(&file, PREFS_MAX_BYTES)?;
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(prefs)) => Ok(prefs),
        _ => Err(EngineError::Io(format!("{} can't be read", file.display()))),
    }
}

/// The settings saved in the settings folder `dir`, with the port the window sends MIDI Time Code
/// to; the defaults when there are none or they can't be read (the app's own folder, which
/// automation roots leave out).
pub(crate) fn load(dir: &Path) -> (MidiSync, Option<String>) {
    let mut prefs = crate::file_access::unconfined(|| read_prefs(dir)).unwrap_or_default();
    let mtc = prefs.remove(MTC_PORT).and_then(|v| v.as_str().map(str::to_owned));
    (prefs.remove(ENTRY).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(), mtc)
}

/// Save `settings` in the preferences of the settings folder `dir`, leaving every other entry as
/// it is. A file that can't be read is not replaced.
fn save(dir: &Path, settings: &MidiSync) -> Result<()> {
    let mut prefs = read_prefs(dir)?;
    prefs.insert(ENTRY.into(), serde_json::to_value(settings).map_err(|e| EngineError::Io(e.to_string()))?);
    let bytes = serde_json::to_vec_pretty(&Value::Object(prefs)).map_err(|e| EngineError::Io(e.to_string()))?;
    crate::io::make_dir(dir)?;
    let tmp = dir.join(format!("{PREFS}.{}.tmp", std::process::id()));
    crate::io::replace_file(&tmp, &dir.join(PREFS), &bytes)
}

/// `setup.midi_beat_clock` without a window. The settings stay in force for this run; with a
/// settings folder they are saved for the next window too (`saved`), and a `note` says why not
/// when they could not be.
pub(crate) fn command(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "setup.midi_beat_clock";
    let mut current = e.midi_sync.clone();
    if e.midi_sync_imported != Some(e.session_serial()) {
        current.import_legacy(e.session());
    }
    // The same ±250 ms as `soundcraft_playback::max_sync_offset_samples`.
    let limit = e.session().sample_rate.samples(0.25);
    let next = current.patched(p, &ports_in_use(e.session()), e.midi_sync_mtc_port.as_deref(), limit, |_| None).map_err(|m| bad(id, m))?;
    e.midi_sync_imported = Some(e.session_serial());
    let changed = next != e.midi_sync;
    e.midi_sync = next;
    let mut out = e.midi_sync.reply();
    if changed {
        let saved = match &e.settings_dir {
            Some(dir) => save(dir, &e.midi_sync),
            None => Err(EngineError::Io("there is no settings folder".into())),
        };
        out["saved"] = json!(saved.is_ok());
        if let Err(err) = saved {
            out["note"] = json!(format!("in force until the app closes, but not saved: {err}"));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sc-midi-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    const ID: &str = "setup.midi_beat_clock";

    /// Without a window the command reads and changes the same settings, kept across sessions and
    /// saved in the window's preferences, other preferences left as they are.
    #[test]
    fn beat_clock_settings_work_without_the_window() {
        let settings = dir("saved");
        std::fs::create_dir_all(&settings).unwrap();
        std::fs::write(settings.join(PREFS), r#"{"track_tint": 0.5, "midi_sync": {"enabled": false}}"#).unwrap();
        let mut e = Engine::default();
        e.set_settings_dir(&settings);
        let ports = json!({"Main": {"enabled": true, "offset_samples": -200}, "DIN": {"enabled": true, "offset_samples": 48}});
        let r = e.execute(ID, &json!({"enabled": true, "ports": ports})).unwrap();
        assert_eq!((&r["ports"], &r["enabled"], &r["saved"]), (&ports, &json!(true), &json!(true)), "{r}");
        assert!(!e.is_dirty(), "it is not the session's");
        e.execute("session.new", &json!({"name": "Next"})).unwrap();
        assert_eq!(e.execute(ID, &json!({})).unwrap()["ports"], ports, "a new session keeps the ports");
        let prefs: Value = serde_json::from_slice(&std::fs::read(settings.join(PREFS)).unwrap()).unwrap();
        assert_eq!(prefs["track_tint"], 0.5, "the window's other preferences stay");
        assert_eq!(prefs[ENTRY]["ports"], ports);
        // The next run, and the window, read them back.
        let mut next = Engine::default();
        next.set_settings_dir(&settings);
        assert_eq!(next.execute(ID, &json!({})).unwrap()["ports"], ports);
        // The checks of the window's command.
        assert!(next.execute(ID, &json!({"destination": "A".repeat(1025)})).is_err());
        assert!(next.execute(ID, &json!({"ports": {"DIN": {"enabled": true, "offset_samples": 48_000}}})).is_err(), "over 250 ms");
        assert!(next.execute(ID, &json!({"bogus": 1})).is_err());
        let r = next.execute(ID, &json!({"ports": {"DIN": null}})).unwrap();
        assert_eq!(r["ports"], json!({"Main": {"enabled": false, "offset_samples": -200}}), "{r}");
        std::fs::remove_dir_all(&settings).unwrap();
    }

    /// A preferences file that can't be read is not replaced: the change holds for this run.
    #[test]
    fn an_unreadable_preferences_file_is_kept() {
        let settings = dir("broken");
        std::fs::create_dir_all(&settings).unwrap();
        std::fs::write(settings.join(PREFS), "{").unwrap();
        let mut e = Engine::default();
        e.set_settings_dir(&settings);
        let r = e.execute(ID, &json!({"enabled": true, "destination": "DIN"})).unwrap();
        assert_eq!((&r["destination"], &r["saved"]), (&json!("DIN"), &json!(false)), "{r}");
        assert_eq!(std::fs::read_to_string(settings.join(PREFS)).unwrap(), "{");
        assert_eq!(e.execute(ID, &json!({})).unwrap()["destination"], "DIN");
        // Without a settings folder too.
        let mut e = Engine::default();
        let r = e.execute(ID, &json!({"enabled": true, "destination": "DIN"})).unwrap();
        assert_eq!(r["saved"], false);
        e.execute("session.new", &json!({"name": "Next"})).unwrap();
        assert_eq!(e.execute(ID, &json!({})).unwrap()["destination"], "DIN");
        std::fs::remove_dir_all(&settings).unwrap();
    }
}
