//! Music and sound effects.
//!
//! The songs are Skyline Lounge and Shuffling Cards. `assets/sounds/make_sounds.py`
//! makes the rest. Everything is mixed here, and handed to the speakers by a thread of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::thread;

/// Samples per second in every sound file.
const RATE: f64 = 44_100.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Track {
    Menu,
    Game,
}

macro_rules! effects {
    ($($(#[$about:meta])* $name:ident $file:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Effect { $($(#[$about])* $name,)* }

        const EFFECTS: &[&[u8]] = &[$(include_bytes!(concat!("../assets/sounds/", $file, ".ogg")),)*];
    };
}

effects! {
    Click "click",
    Deal "deal",
    Flip "flip",
    /// It's this player's turn.
    Turn "turn",
    /// The turn moved to someone else.
    Pass "pass",
    Wrong "wrong",
    /// Someone else got their character.
    Solved "solved",
    /// This player got theirs.
    Win "win",
    Join "join",
    Leave "leave",
    /// Time is nearly up.
    Tick "tick",
    /// Timed to the podium: steps at 0.2, 0.6 and 1 s, the winner at 1.6 s.
    Fanfare "fanfare",
    /// Someone used an emote.
    Emote "emote",
    /// The studio logo being gnawed to chips. `splash.rs` is timed to it.
    Studio "studio",
}

const TRACKS: [&[u8]; 2] = [include_bytes!("../assets/sounds/menu.ogg"), include_bytes!("../assets/sounds/game.ogg")];

/// How loud each kind of sound is, from 0 to 1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Volume {
    /// Turns everything up or down together.
    pub all: f32,
    pub music: f32,
    pub effects: f32,
    /// The bells that say it's your turn.
    pub turn: f32,
}

impl Default for Volume {
    fn default() -> Self {
        // Music starts low because people are talking over it.
        Self { all: 1.0, music: 0.45, effects: 0.6, turn: 0.7 }
    }
}

impl Volume {
    fn file() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA").map(PathBuf::from);
        let base = base.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
        Some(base.join("identity-crisis").join("volume.txt"))
    }

    fn read(text: &str) -> Self {
        let mut volume = Self::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let Ok(value) = value.trim().parse::<f32>() else { continue };
            let value = if value.is_finite() { (value / 100.0).clamp(0.0, 1.0) } else { continue };
            match name.trim() {
                "all" => volume.all = value,
                "music" => volume.music = value,
                "effects" => volume.effects = value,
                "turn" => volume.turn = value,
                _ => {}
            }
        }
        volume
    }

    fn write(&self) -> String {
        let lines = [("all", self.all), ("music", self.music), ("effects", self.effects), ("turn", self.turn)];
        lines.map(|(name, level)| format!("{name}={:.0}\n", level * 100.0)).concat()
    }

    pub fn load() -> Self {
        Self::file().and_then(|file| std::fs::read_to_string(file).ok()).map_or_else(Self::default, |text| Self::read(&text))
    }

    /// Remembers the volume for next time. Not worth an error if it can't.
    pub fn save(&self) {
        if let Some(file) = Self::file() {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(file, self.write());
        }
    }
}

type Clip = Arc<Vec<[i16; 2]>>;

/// Reads a whole sound file.
fn decode(file: &[u8]) -> Option<Clip> {
    let mut reader = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(file)).ok()?;
    let mut samples = Vec::new();
    while let Some(packet) = reader.read_dec_packet_itl().ok()? {
        samples.extend(packet.chunks_exact(2).map(|s| [s[0], s[1]]));
    }
    // The file says exactly where it ends, which keeps loops seamless.
    if let Some(end) = reader.get_last_absgp() {
        samples.truncate(end as usize);
    }
    Some(Arc::new(samples))
}

/// Something playing once.
struct Voice {
    effect: Effect,
    /// In samples. Negative while waiting to start.
    at: f64,
    left: f32,
    right: f32,
    /// Being cut short, quickly but without a click.
    fading: bool,
}

#[derive(Default)]
struct Song {
    clip: Option<Clip>,
    at: f64,
    /// Fades between 0 and 1.
    level: f32,
}

#[derive(Default)]
pub struct Mixer {
    volume: Volume,
    songs: [Song; 2],
    track: Option<Track>,
    effects: Vec<Option<Clip>>,
    voices: Vec<Voice>,
    /// Follows `volume.music`, so moving the slider doesn't crackle.
    music_now: f32,
    /// Follows `volume.all` the same way.
    all_now: f32,
    /// How far the music is turned down under a big moment.
    duck: f32,
}

/// Seconds for one track to fade into the other.
const CROSSFADE: f64 = 1.6;

/// The clip at a position between two samples.
fn sample(clip: &[[i16; 2]], at: f64, looping: bool) -> Option<[f32; 2]> {
    let i = at as usize;
    let a = *clip.get(i)?;
    let b = clip.get(i + 1).or(if looping { clip.first() } else { None }).copied().unwrap_or(a);
    let part = at.fract() as f32;
    Some([0, 1].map(|side| (f32::from(a[side]) * (1.0 - part) + f32::from(b[side]) * part) / 32768.0))
}

impl Mixer {
    /// The next moment of sound, left and right.
    fn next(&mut self, rate: f64) -> [f32; 2] {
        let step = RATE / rate;
        let glide = (1.0 / (0.03 * rate)) as f32;
        self.music_now += (self.volume.music - self.music_now) * glide;
        self.all_now += (self.volume.all - self.all_now) * glide;
        let quiet = self.voices.iter().any(|v| matches!(v.effect, Effect::Win | Effect::Fanfare) && v.at > 0.0);
        self.duck += (if quiet { 0.25 } else { 1.0 } - self.duck) * (1.0 / (0.25 * rate)) as f32;

        let mut out = [0.0_f32; 2];
        let fade = (1.0 / (CROSSFADE * rate)) as f32;
        for (i, song) in self.songs.iter_mut().enumerate() {
            let Some(clip) = song.clip.as_ref().filter(|c| !c.is_empty()) else { continue };
            let wanted = self.track.is_some_and(|t| t as usize == i);
            song.level = (song.level + if wanted { fade } else { -fade }).clamp(0.0, 1.0);
            if song.level <= 0.0 {
                // Starts from the top next time.
                song.at = 0.0;
                continue;
            }
            if let Some(s) = sample(clip, song.at, true) {
                // Squared to sound even, since hearing isn't linear.
                let gain = song.level * song.level * self.music_now * self.music_now * self.duck * 1.6;
                out[0] += s[0] * gain;
                out[1] += s[1] * gain;
            }
            song.at = (song.at + step) % clip.len() as f64;
        }

        let Self { voices, effects, volume, .. } = self;
        voices.retain_mut(|voice| {
            if voice.at < 0.0 {
                voice.at += step;
                return true;
            }
            let Some(clip) = effects.get(voice.effect as usize).and_then(Option::as_ref) else { return false };
            let Some(s) = sample(clip, voice.at, false) else { return false };
            let level = if voice.effect == Effect::Turn { volume.turn } else { volume.effects };
            out[0] += s[0] * voice.left * level * level * 1.6;
            out[1] += s[1] * voice.right * level * level * 1.6;
            voice.at += step;
            if voice.fading {
                let keep = (-25.0 / rate).exp() as f32;
                (voice.left, voice.right) = (voice.left * keep, voice.right * keep);
            }
            voice.left.max(voice.right) > 0.001
        });
        // Rounds off the very loudest moments instead of crackling.
        out.map(|s| s * self.all_now * self.all_now).map(|s| if s.abs() < 0.7 { s } else { s.signum() * (0.7 + 0.3 * ((s.abs() - 0.7) / 0.3).tanh()) })
    }

    fn play(&mut self, effect: Effect, delay: f32, gain: f32, side: f32) {
        // Enough for a full table being dealt. More would only be noise.
        if self.voices.len() < 40 {
            let angle = (side.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            let at = -f64::from(delay) * RATE;
            self.voices.push(Voice { effect, at, left: angle.cos() * gain * 1.414, right: angle.sin() * gain * 1.414, fading: false });
        }
    }
}

/// The speakers have been opened, or there aren't any.
static TRIED: AtomicBool = AtomicBool::new(false);

static MIXER: LazyLock<Mutex<Mixer>> = LazyLock::new(Mutex::default);

fn mixer() -> MutexGuard<'static, Mixer> {
    MIXER.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Opens the speakers and loads everything in the background.
pub fn start() {
    {
        let mut mixer = mixer();
        mixer.volume = Volume::load();
        mixer.duck = 1.0;
    }
    thread::spawn(|| {
        let effects = EFFECTS.iter().map(|file| decode(file)).collect();
        mixer().effects = effects;
        for (i, file) in TRACKS.iter().enumerate() {
            let clip = decode(file);
            mixer().songs[i].clip = clip;
        }
    });
    #[cfg(windows)]
    thread::spawn(speakers::run);
}

pub fn play(effect: Effect) {
    play_at(effect, 0.0, 1.0, 0.0);
}

/// Plays a sound after `delay` seconds. `side` runs from -1, left, to 1, right.
pub fn play_at(effect: Effect, delay: f32, gain: f32, side: f32) {
    mixer().play(effect, delay, gain, side);
}

/// Cuts a sound short.
pub fn stop(effect: Effect) {
    let mut mixer = mixer();
    mixer.voices.retain(|v| v.effect != effect || v.at >= 0.0);
    mixer.voices.iter_mut().filter(|v| v.effect == effect).for_each(|v| v.fading = true);
}

/// Whether the effects are loaded and the speakers have been opened, or tried.
pub fn ready() -> bool {
    (cfg!(not(windows)) || TRIED.load(Ordering::Relaxed)) && !mixer().effects.is_empty()
}

/// Drops sounds that haven't started yet, when the screen they belong to is gone.
pub fn cancel_waiting() {
    mixer().voices.retain(|v| v.at >= 0.0);
}

/// Fades to this track, or to silence.
pub fn music(track: Option<Track>) {
    mixer().track = track;
}

pub fn volume() -> Volume {
    mixer().volume
}

pub fn set_volume(volume: Volume) {
    mixer().volume = volume;
}

#[cfg(windows)]
mod speakers {
    use super::mixer;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Keeps sound going, moving to new speakers or headphones when Windows does.
    pub fn run() {
        let host = cpal::default_host();
        let mut playing: Option<(Stream, Option<cpal::DeviceId>)> = None;
        let broken = Arc::new(AtomicBool::new(false));
        loop {
            let device = host.default_output_device();
            let id = device.as_ref().and_then(|d| d.id().ok());
            let moved = playing.as_ref().is_some_and(|(_, old)| *old != id);
            if moved || broken.swap(false, Ordering::Relaxed) {
                playing = None;
            }
            if playing.is_none() {
                playing = device.and_then(|d| open(&d, &broken)).map(|stream| (stream, id));
            }
            super::TRIED.store(true, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    fn open(device: &cpal::Device, broken: &Arc<AtomicBool>) -> Option<Stream> {
        let config = device.default_output_config().ok()?;
        let format = config.sample_format();
        let config = config.config();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(device, &config, broken),
            SampleFormat::I16 => build::<i16>(device, &config, broken),
            SampleFormat::I32 => build::<i32>(device, &config, broken),
            SampleFormat::I24 => build::<cpal::I24>(device, &config, broken),
            SampleFormat::U8 => build::<u8>(device, &config, broken),
            _ => None,
        }?;
        stream.play().ok()?;
        Some(stream)
    }

    fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: &StreamConfig, broken: &Arc<AtomicBool>) -> Option<Stream> {
        let channels = usize::from(config.channels).max(1);
        let rate = f64::from(config.sample_rate);
        let broken = broken.clone();
        let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut mixer = mixer();
            for frame in out.chunks_mut(channels) {
                let [left, right] = mixer.next(rate);
                for (i, spot) in frame.iter_mut().enumerate() {
                    // Surround speakers past the first two stay silent.
                    let value = match (channels, i) {
                        (1, _) => (left + right) / 2.0,
                        (_, 0) => left,
                        (_, 1) => right,
                        _ => 0.0,
                    };
                    *spot = T::from_sample(value);
                }
            }
        };
        let failed = move |error| {
            // A short hiccup fixes itself. Anything else needs a fresh start.
            if !matches!(error, cpal::StreamError::BufferUnderrun) {
                broken.store(true, Ordering::Relaxed);
            }
        };
        device.build_output_stream(config, fill, failed, None).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded() -> Mixer {
        let mut mixer = Mixer { duck: 1.0, ..Default::default() };
        mixer.effects = EFFECTS.iter().map(|file| decode(file)).collect();
        for (song, file) in mixer.songs.iter_mut().zip(TRACKS) {
            song.clip = decode(file);
        }
        mixer
    }

    fn run(mixer: &mut Mixer, secs: f64, rate: f64) -> Vec<[f32; 2]> {
        (0..(secs * rate) as usize).map(|_| mixer.next(rate)).collect()
    }

    fn loudest(sound: &[[f32; 2]]) -> f32 {
        sound.iter().flatten().fold(0.0, |a, s| a.max(s.abs()))
    }

    #[test]
    fn every_sound_loads_and_is_heard() {
        let mut mixer = loaded();
        for (i, clip) in mixer.effects.iter().enumerate() {
            assert!(clip.as_ref().is_some_and(|c| c.len() > 4_000), "effect {i}");
        }
        // 80 and 88 bars at 113 beats a minute, to the sample.
        let lengths: Vec<usize> = mixer.songs.iter().map(|s| s.clip.as_ref().unwrap().len()).collect();
        assert_eq!(lengths, [7_493_097, 8_242_407]);
        assert_eq!(loudest(&run(&mut mixer, 0.5, 48_000.0)), 0.0, "silent until asked");
        for effect in [Effect::Click, Effect::Turn, Effect::Fanfare] {
            mixer.play(effect, 0.5, 1.0, 0.0);
            assert_eq!(loudest(&run(&mut mixer, 0.49, 48_000.0)), 0.0, "{effect:?} waits");
            assert!(loudest(&run(&mut mixer, 6.0, 48_000.0)) > 0.05, "{effect:?} is heard");
            assert!(mixer.voices.is_empty(), "{effect:?} ends");
        }
    }

    #[test]
    fn a_sound_can_be_cut_short_without_a_click() {
        let mut mixer = loaded();
        mixer.play(Effect::Studio, 0.0, 1.0, 0.0);
        run(&mut mixer, 1.8, 48_000.0);
        mixer.voices[0].fading = true;
        run(&mut mixer, 0.15, 48_000.0);
        assert!(loudest(&run(&mut mixer, 0.05, 48_000.0)) < 0.02);
        run(&mut mixer, 0.3, 48_000.0);
        assert!(mixer.voices.is_empty());
    }

    #[test]
    fn music_fades_across_and_loops() {
        let mut mixer = loaded();
        mixer.track = Some(Track::Menu);
        assert!(loudest(&run(&mut mixer, 4.0, 48_000.0)) > 0.03);
        assert!((mixer.songs[0].at - 4.0 * RATE).abs() < 2.0, "plays at the right speed on any speakers");
        mixer.track = Some(Track::Game);
        run(&mut mixer, 2.0, 48_000.0);
        assert_eq!((mixer.songs[0].level, mixer.songs[1].level), (0.0, 1.0));
        mixer.songs[1].at = 8_242_407.0 - 1000.0;
        let across = run(&mut mixer, 0.1, 44_100.0);
        assert!(mixer.songs[1].at < 4_000.0, "back at the start");
        let jump = across.windows(2).map(|w| (w[0][0] - w[1][0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.08, "no click at the seam: {jump}");
        mixer.volume.all = 0.0;
        run(&mut mixer, 1.0, 48_000.0);
        assert!(loudest(&run(&mut mixer, 0.5, 48_000.0)) < 0.0001);
    }

    #[test]
    fn everything_at_once_never_crackles() {
        let mut mixer = loaded();
        mixer.volume = Volume { all: 1.0, music: 1.0, effects: 1.0, turn: 1.0 };
        mixer.track = Some(Track::Menu);
        run(&mut mixer, 17.0, 44_100.0);
        for effect in [Effect::Fanfare, Effect::Win, Effect::Turn, Effect::Solved, Effect::Wrong, Effect::Deal, Effect::Flip] {
            mixer.play(effect, 0.0, 1.0, 0.3);
        }
        assert!(loudest(&run(&mut mixer, 6.0, 44_100.0)) <= 1.0);
    }

    #[test]
    fn volume_is_remembered_and_nonsense_ignored() {
        let volume = Volume { all: 0.5, music: 0.2, effects: 0.0, turn: 1.0 };
        assert_eq!(Volume::read(&volume.write()), volume);
        assert_eq!(Volume::read("music=lots\nwhat\nturn=NaN\neffects=900"), Volume { effects: 1.0, ..Default::default() });
    }

    /// Saves a pretend game as raw sound, to listen to or measure.
    #[test]
    fn save_a_sample() {
        let Ok(path) = std::env::var("SAVE_SOUND") else { return };
        let mut mixer = loaded();
        let mut out = Vec::new();
        mixer.track = Some(Track::Menu);
        out.extend(run(&mut mixer, 22.0, 48_000.0));
        mixer.track = Some(Track::Game);
        for i in 0..3 {
            mixer.play(Effect::Deal, i as f32 * 0.09, 0.8, i as f32 - 1.0);
            mixer.play(Effect::Flip, 0.6 + i as f32 * 0.09, 0.8, i as f32 - 1.0);
        }
        for (effect, at) in [(Effect::Turn, 3.0), (Effect::Wrong, 7.0), (Effect::Pass, 9.0), (Effect::Solved, 11.0), (Effect::Win, 14.0)] {
            mixer.play(effect, at, 1.0, 0.0);
        }
        out.extend(run(&mut mixer, 19.0, 48_000.0));
        mixer.track = None;
        mixer.play(Effect::Fanfare, 0.0, 1.0, 0.0);
        out.extend(run(&mut mixer, 5.5, 48_000.0));
        let bytes: Vec<u8> = out.iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(path, bytes).unwrap();
    }
}
