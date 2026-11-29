//! The buffer a device returns to when the choice goes back to the device default.
//!
//! Core Audio keeps one buffer size per device for each process, and cpal 0.18.2 sets it only for
//! `BufferSize::Fixed`: a stream opened with `BufferSize::Default` after a fixed size runs at that
//! fixed size until the app quits. So before the first fixed size on a device, the size the
//! process starts with (the device's own) is read from a stream that is built and never started,
//! and a later device-default stream first sets that size back the same way. Hosts that keep
//! nothing between streams build nothing extra: a WASAPI shared-mode stream asks for its own
//! period each time, and an ASIO driver's default is its preferred size, which cpal reads every
//! time it creates the buffers.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// Whether `host` (a cpal host name, `HostId::name`) keeps a device's buffer size for the whole
/// process, so a device-default stream must set it back itself: Core Audio only.
pub(crate) fn keeps_buffer_per_process(host: &str) -> bool {
    host == "CoreAudio"
}

/// What this process knows about one device's buffer.
#[derive(Debug, Clone, Copy)]
struct Entry {
    /// The size the device ran at before this process set one (`None`: it could not be read).
    default: Option<u32>,
    /// Whether this process may have left the device at another size than `default`.
    changed: bool,
}

/// The devices' own buffer sizes, by device id, as this process found them.
#[derive(Debug, Default)]
pub(crate) struct DeviceBuffers(Mutex<BTreeMap<String, Entry>>);

impl DeviceBuffers {
    pub(crate) const fn new() -> DeviceBuffers {
        DeviceBuffers(Mutex::new(BTreeMap::new()))
    }

    /// Call before a stream on the device `key` of `host` is built with `asked`.
    /// `throwaway(buffer)` builds a stream on that device with `buffer`, never starts it, and
    /// returns the size it reports (`None` when it does not build or report).
    /// - A fixed size on a device seen for the first time: a device-default throwaway reads the
    ///   size the device had before this process set one.
    /// - The device default after another size: a throwaway at the size read first sets the
    ///   device back to it, so the stream that follows runs there.
    ///
    /// When the first size could not be read, nothing is guessed: the device-default stream
    /// opens as before, and the reports name the size it runs at.
    pub(crate) fn before_build(&self, host: &str, key: &str, asked: cpal::BufferSize, mut throwaway: impl FnMut(cpal::BufferSize) -> Option<u32>) {
        if !keeps_buffer_per_process(host) {
            return;
        }
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match asked {
            cpal::BufferSize::Fixed(n) => {
                let entry = known.entry(key.to_string()).or_insert_with(|| Entry { default: throwaway(cpal::BufferSize::Default), changed: false });
                entry.changed = entry.default != Some(n);
            }
            cpal::BufferSize::Default => {
                if let Some(entry) = known.get_mut(key)
                    && entry.changed
                    && let Some(n) = entry.default
                {
                    entry.changed = throwaway(cpal::BufferSize::Fixed(n)) != Some(n);
                }
            }
        }
    }
}

/// This process's devices.
static DEVICES: DeviceBuffers = DeviceBuffers::new();

/// [`DeviceBuffers::before_build`] for a stream about to be built on `device` with `config` in
/// `format` (an output stream when `output`). The throwaway runs at the device's current rate, so
/// it switches no rate; only its buffer size differs from the stream that follows.
pub(crate) fn prepare(device: &cpal::Device, config: cpal::StreamConfig, format: cpal::SampleFormat, output: bool) {
    use cpal::traits::DeviceTrait;
    let Ok(id) = device.id() else { return };
    DEVICES.before_build(id.host().name(), &id.to_string(), config.buffer_size, |buffer_size| {
        let current = if output { device.default_output_config() } else { device.default_input_config() };
        let config = cpal::StreamConfig { sample_rate: current.ok()?.sample_rate(), buffer_size, ..config };
        let stream = if output {
            device.build_output_stream_raw(config, format, |_: &mut cpal::Data, _: &cpal::OutputCallbackInfo| {}, |_| {}, None)
        } else {
            device.build_input_stream_raw(config, format, |_: &cpal::Data, _: &cpal::InputCallbackInfo| {}, |_| {}, None)
        };
        stream.ok().and_then(|s| crate::stream::running_buffer(&s))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::BufferSize::{Default, Fixed};

    /// Runs `asked` in order on one device of `host` whose own size is 512 and which runs at
    /// whatever the last stream (or throwaway) set; returns the throwaways built.
    fn throwaways(host: &str, asked: &[cpal::BufferSize]) -> Vec<cpal::BufferSize> {
        let buffers = DeviceBuffers::new();
        let mut running = 512;
        let mut built = Vec::new();
        for &a in asked {
            buffers.before_build(host, "UFX", a, |b| {
                built.push(b);
                if let Fixed(n) = b {
                    running = n;
                }
                Some(running)
            });
            if let Fixed(n) = a {
                running = n;
            }
        }
        built
    }

    /// Device default, 64, device default. Core Audio reads the device's own size before 64
    /// and sets it back before the second default; WASAPI and ASIO keep nothing between streams.
    #[test]
    fn only_core_audio_sets_the_device_back_to_its_own_buffer() {
        let sequence = [Default, Fixed(64), Default];
        assert_eq!(throwaways("CoreAudio", &sequence), [Default, Fixed(512)]);
        for host in ["WASAPI", "ASIO", "ALSA", "JACK"] {
            assert!(throwaways(host, &sequence).is_empty(), "{host}");
        }
    }

    /// A device first opened with a fixed size: its own size is still the one read before it.
    #[test]
    fn a_device_first_opened_at_a_fixed_size_goes_back_to_the_size_it_had_before() {
        assert_eq!(throwaways("CoreAudio", &[Fixed(64), Fixed(128), Default, Default]), [Default, Fixed(512)]);
        // Never moved off its own size: nothing to set back.
        assert_eq!(throwaways("CoreAudio", &[Default, Fixed(512), Default]), [Default]);
    }

    /// A size that could not be read is not guessed (and not read again later, when the device may
    /// already be at a fixed size).
    #[test]
    fn an_unreadable_size_is_never_guessed() {
        let buffers = DeviceBuffers::new();
        let mut built = Vec::new();
        for a in [Fixed(64), Default, Fixed(128), Default] {
            buffers.before_build("CoreAudio", "UFX", a, |b| {
                built.push(b);
                None
            });
        }
        assert_eq!(built, [Default]);
    }

    /// Each device has its own size.
    #[test]
    fn devices_are_kept_apart() {
        let buffers = DeviceBuffers::new();
        let mut built = Vec::new();
        for (key, a) in [("UFX", Fixed(64)), ("Built-in", Fixed(64)), ("UFX", Default)] {
            buffers.before_build("CoreAudio", key, a, |b| {
                built.push((key, b));
                Some(if key == "UFX" { 256 } else { 512 })
            });
        }
        assert_eq!(built, [("UFX", Default), ("Built-in", Default), ("UFX", Fixed(256))]);
    }
}
