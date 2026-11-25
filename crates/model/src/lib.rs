//! Compatibility facade for SoundCraft's shared session document crate.
//!
//! Engine and UI adapters depend on this name, while the wire schema, JSON reader/writer,
//! validation, and bundle format live in `craft-scraft-format`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use craft_scraft_format::*;

mod midi_input;

pub use midi_input::MidiInput;

/// Where a track's input channels come from, on a device with a given number of inputs.
#[derive(Debug, Clone, Copy)]
pub enum HardwareInput<'a> {
    /// A legacy numbered route (`In 3`, `In 3-4`): consecutive channels from `first`, wrapped to
    /// the device width.
    Numbered { first: usize, width: usize },
    /// A named I/O Setup path or sub-path that fits the track and the device.
    Named(InputRoute<'a>),
}

impl HardwareInput<'_> {
    /// The device channel (0-based) that feeds the track's channel `k`. Allocation-free, for the
    /// audio thread.
    pub fn channel(&self, k: usize) -> Option<usize> {
        match self {
            HardwareInput::Numbered { first, width } => Some(first.saturating_add(k) % (*width).max(1)),
            HardwareInput::Named(route) => route.channel(k),
        }
    }
}

/// Every named input route: each path, then its sub-paths.
pub fn input_routes(session: &Session) -> impl Iterator<Item = InputRoute<'_>> {
    session.inputs.iter().flat_map(|path| {
        std::iter::once(InputRoute { path, subpath: None }).chain(path.subpaths.iter().map(move |sub| InputRoute { path, subpath: Some(sub) }))
    })
}

/// The track's hardware input. A named path or sub-path needs the track's format and every one
/// of its channels on the current device. Legacy numbered routes keep their wrap behaviour.
pub fn hardware_input<'a>(session: &'a Session, track: &Track, device_channels: usize) -> Option<HardwareInput<'a>> {
    match &track.mixer.input {
        Route::Input(name) => {
            let route = session.find_input(name)?;
            let fits = route.format() == track.format && (0..track.format.channels()).all(|k| route.channel(k).is_some_and(|c| c < device_channels));
            fits.then_some(HardwareInput::Named(route))
        }
        Route::Hardware(name) => {
            let first =
                name.trim_start_matches("In ").split(['-', ' ']).next().and_then(|n| n.parse::<usize>().ok()).map_or(0, |n| n.saturating_sub(1));
            Some(HardwareInput::Numbered { first, width: device_channels })
        }
        _ => Some(HardwareInput::Numbered { first: 0, width: device_channels }),
    }
}
