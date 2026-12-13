//! Setup › MIDI › MIDI Input Filter: which MIDI messages a record pass keeps.
//!
//! The filter acts on recordings only. What a keyboard plays through record-enabled and
//! input-monitored tracks is not filtered.
//!
//! Stored in the session's edit state:
//!
//! - `midi.filter.mode=<all|only|except>` (a text flag): record everything, only the checked
//!   messages, or everything except them. A session saved before there were modes has none; it
//!   reads as "except" when a kind is checked (what the checked kinds meant then) and as "all"
//!   otherwise.
//! - `midi.filter.<kind>` (flags): the checked message kinds ([`MIDI_FILTER_KINDS`]).
//! - `midi.filter.cc.<1..=8>` (values): up to eight controller rows, each a controller number
//!   (0–127). Controllers are chosen by these rows only: there is no check for every controller,
//!   so a controller counts as checked exactly when its number is in a row. (A `midi.filter.cc`
//!   flag that an older build could store is not read.)

use soundcraft_model::{EditState, Session};

/// The message kinds the filter tells apart, as commands and the session name them.
/// Controllers are not among them: the controller rows choose those.
pub const MIDI_FILTER_KINDS: [&str; 7] = ["notes", "pitch_bend", "mono_aftertouch", "poly_aftertouch", "program", "sysex", "realtime"];

/// How many controller rows the filter has.
pub const MIDI_FILTER_CONTROLLER_ROWS: usize = 8;

const MODE_KEY: &str = "midi.filter.mode=";

/// What the filter does with the checked messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MidiFilterMode {
    /// Record every message; the checks are kept for later.
    #[default]
    All,
    /// Record only the checked messages.
    Only,
    /// Record every message except the checked ones.
    AllExcept,
}

impl MidiFilterMode {
    pub const ALL: [MidiFilterMode; 3] = [MidiFilterMode::All, MidiFilterMode::Only, MidiFilterMode::AllExcept];

    pub const fn id(self) -> &'static str {
        match self {
            MidiFilterMode::All => "all",
            MidiFilterMode::Only => "only",
            MidiFilterMode::AllExcept => "except",
        }
    }

    pub fn parse(id: &str) -> Option<MidiFilterMode> {
        MidiFilterMode::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// The MIDI Input Filter as the session holds it. Read once per take rather than per message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MidiInputFilter {
    pub mode: MidiFilterMode,
    /// The checked kinds, one bit per entry of [`MIDI_FILTER_KINDS`].
    pub kinds: u8,
    /// The controller rows: a controller number, or an empty row.
    pub controllers: [Option<u8>; MIDI_FILTER_CONTROLLER_ROWS],
}

/// The place of `kind` in [`MIDI_FILTER_KINDS`].
pub fn kind_index(kind: &str) -> Option<usize> {
    MIDI_FILTER_KINDS.iter().position(|k| *k == kind)
}

/// The kind of a MIDI message by its status byte (see [`MIDI_FILTER_KINDS`]); `None` for a
/// controller, which the controller rows decide.
pub fn message_kind(status: u8) -> Option<usize> {
    Some(match status & 0xF0 {
        0x80 | 0x90 => 0,
        0xE0 => 1,
        0xD0 => 2,
        0xA0 => 3,
        0xC0 => 4,
        0xB0 => return None,
        _ if status == 0xF0 || status == 0xF7 => 5,
        _ => 6,
    })
}

fn kind_key(kind: &str) -> String {
    format!("midi.filter.{kind}")
}

fn controller_key(row: usize) -> String {
    format!("midi.filter.cc.{}", row + 1)
}

impl MidiInputFilter {
    /// The filter stored in `s`.
    pub fn of(s: &Session) -> MidiInputFilter {
        Self::of_edit(&s.edit)
    }

    pub fn of_edit(edit: &EditState) -> MidiInputFilter {
        let mut kinds = 0u8;
        for (i, k) in MIDI_FILTER_KINDS.iter().enumerate() {
            if edit.flag(&kind_key(k)) {
                kinds |= 1 << i;
            }
        }
        let stored = edit.flags.iter().find_map(|f| f.strip_prefix(MODE_KEY)).and_then(MidiFilterMode::parse);
        // Before there were modes, a checked kind was one kept out of recordings.
        let mode = stored.unwrap_or(if kinds != 0 { MidiFilterMode::AllExcept } else { MidiFilterMode::All });
        let mut controllers = [None; MIDI_FILTER_CONTROLLER_ROWS];
        for (row, c) in controllers.iter_mut().enumerate() {
            *c = edit.values.get(&controller_key(row)).filter(|v| v.is_finite() && (0.0..=127.0).contains(*v)).map(|v| *v as u8);
        }
        MidiInputFilter { mode, kinds, controllers }
    }

    /// Write the filter into `edit`, replacing what was there.
    pub fn store(&self, edit: &mut EditState) {
        edit.flags.retain(|f| !f.starts_with(MODE_KEY));
        edit.flags.insert(format!("{MODE_KEY}{}", self.mode.id()));
        for (i, k) in MIDI_FILTER_KINDS.iter().enumerate() {
            edit.set_flag(&kind_key(k), self.kinds & (1 << i) != 0);
        }
        for (row, c) in self.controllers.iter().enumerate() {
            match c {
                Some(n) => {
                    edit.values.insert(controller_key(row), f64::from((*n).min(127)));
                }
                None => {
                    edit.values.remove(&controller_key(row));
                }
            }
        }
    }

    pub fn checked(&self, kind: usize) -> bool {
        kind < MIDI_FILTER_KINDS.len() && self.kinds & (1 << kind) != 0
    }

    pub fn set_checked(&mut self, kind: usize, on: bool) {
        if kind < MIDI_FILTER_KINDS.len() {
            if on {
                self.kinds |= 1 << kind;
            } else {
                self.kinds &= !(1 << kind);
            }
        }
    }

    /// Whether the message with `status` and first data byte `data1` is one of the checked ones.
    /// A controller is when its number is in a row.
    fn matches(&self, status: u8, data1: u8) -> bool {
        match message_kind(status) {
            Some(kind) => self.checked(kind),
            None => self.controllers.contains(&Some(data1 & 0x7F)),
        }
    }

    /// Whether a record pass keeps the message with `status` and first data byte `data1`.
    pub fn records(&self, status: u8, data1: u8) -> bool {
        match self.mode {
            MidiFilterMode::All => true,
            MidiFilterMode::Only => self.matches(status, data1),
            MidiFilterMode::AllExcept => !self.matches(status, data1),
        }
    }

    /// The kinds a record pass keeps out entirely, for the command's reply (controllers, which
    /// the rows decide one by one, are not listed).
    pub fn filtered(&self) -> Vec<&'static str> {
        MIDI_FILTER_KINDS
            .iter()
            .enumerate()
            .filter(|(i, _)| match self.mode {
                MidiFilterMode::All => false,
                MidiFilterMode::Only => !self.checked(*i),
                MidiFilterMode::AllExcept => self.checked(*i),
            })
            .map(|(_, k)| *k)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(mode: MidiFilterMode, kinds: &[&str], controllers: &[u8]) -> MidiInputFilter {
        let mut f = MidiInputFilter { mode, ..Default::default() };
        for k in kinds {
            f.set_checked(kind_index(k).unwrap(), true);
        }
        for (row, c) in controllers.iter().enumerate() {
            f.controllers[row] = Some(*c);
        }
        f
    }

    #[test]
    fn there_is_no_master_controller_check_the_rows_decide() {
        assert!(kind_index("cc").is_none(), "controllers are chosen by the rows only");
        // All Except with row 64: only the sustain pedal is kept out.
        let f = filter(MidiFilterMode::AllExcept, &[], &[64]);
        assert!(!f.records(0xB0, 64) && !f.records(0xB7, 64));
        assert!(f.records(0xB0, 1) && f.records(0xB0, 7) && f.records(0x90, 60) && f.records(0xE0, 0));
        // Only with row 1 and notes unchecked: only the mod wheel is recorded.
        let f = filter(MidiFilterMode::Only, &[], &[1]);
        assert!(f.records(0xB0, 1) && f.records(0xB3, 1));
        assert!(!f.records(0xB0, 64) && !f.records(0x90, 60) && !f.records(0x80, 60) && !f.records(0xE0, 0));
    }

    #[test]
    fn all_records_everything_whatever_is_checked() {
        let f = filter(MidiFilterMode::All, &["notes"], &[1]);
        assert!(f.records(0x90, 60) && f.records(0xB0, 1) && f.records(0xE0, 0));
        assert!(f.filtered().is_empty());
    }

    #[test]
    fn only_records_the_checked_kinds_and_controllers() {
        let f = filter(MidiFilterMode::Only, &["notes"], &[64]);
        assert!(f.records(0x90, 60) && f.records(0x81, 60), "notes on any channel, on and off");
        assert!(f.records(0xB3, 64), "the sustain pedal is in a controller row");
        assert!(!f.records(0xB0, 1), "the mod wheel is not");
        assert!(!f.records(0xE0, 0) && !f.records(0xC0, 5) && !f.records(0xD0, 9) && !f.records(0xA0, 60));
        assert_eq!(f.filtered(), ["pitch_bend", "mono_aftertouch", "poly_aftertouch", "program", "sysex", "realtime"]);
    }

    #[test]
    fn all_except_keeps_out_the_checked_kinds_and_controllers() {
        let f = filter(MidiFilterMode::AllExcept, &["pitch_bend"], &[1, 11]);
        assert!(!f.records(0xE0, 0) && !f.records(0xB0, 1) && !f.records(0xB5, 11));
        assert!(f.records(0x90, 60) && f.records(0xB0, 64) && f.records(0xC0, 3));
        assert_eq!(f.filtered(), ["pitch_bend"]);
    }

    #[test]
    fn system_messages_have_their_own_kinds() {
        let f = filter(MidiFilterMode::AllExcept, &["sysex"], &[]);
        assert!(!f.records(0xF0, 0x7E) && f.records(0xF8, 0));
        let f = filter(MidiFilterMode::AllExcept, &["realtime"], &[]);
        assert!(f.records(0xF0, 0x7E) && !f.records(0xF8, 0) && !f.records(0xFE, 0));
    }

    #[test]
    fn the_filter_round_trips_through_the_session_and_reads_old_sessions() {
        let mut s = Session::default();
        assert_eq!(MidiInputFilter::of(&s), MidiInputFilter::default(), "nothing stored: record everything");
        // A session from before the modes: a checked kind was kept out.
        s.edit.set_flag("midi.filter.program", true);
        let old = MidiInputFilter::of(&s);
        assert_eq!(old.mode, MidiFilterMode::AllExcept);
        assert!(!old.records(0xC0, 1) && old.records(0x90, 60));

        let f = filter(MidiFilterMode::Only, &["notes", "sysex"], &[7, 64]);
        f.store(&mut s.edit);
        assert_eq!(MidiInputFilter::of(&s), f);
        let none = filter(MidiFilterMode::All, &[], &[]);
        none.store(&mut s.edit);
        assert_eq!(MidiInputFilter::of(&s), none, "rows and checks are cleared");
        assert!(!s.edit.values.keys().any(|k| k.starts_with("midi.filter.cc.")));
    }
}
