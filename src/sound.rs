//! The "your turn" chime, made from scratch so there is no sound file to ship.

use std::sync::OnceLock;

/// Two soft bell notes, the second a little higher.
fn chime() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        const RATE: u32 = 44_100;
        let notes = [(0.0_f32, 659.3_f32), (0.16, 880.0)];
        let samples: Vec<i16> = (0..(RATE as f32 * 0.9) as u32)
            .map(|n| {
                let t = n as f32 / RATE as f32;
                let mut sum = 0.0;
                for (start, pitch) in notes {
                    let t = t - start;
                    if t > 0.0 {
                        let wave = |times: f32| (std::f32::consts::TAU * pitch * times * t).sin();
                        let volume = (t / 0.008).min(1.0) * (-6.0 * t).exp();
                        sum += volume * (wave(1.0) + 0.25 * wave(2.0) + 0.08 * wave(3.0));
                    }
                }
                // Quiet enough to sit under voice chat, and faded to silence.
                (sum * 0.16 * ((0.9 - t) / 0.1).min(1.0) * f32::from(i16::MAX)) as i16
            })
            .collect();
        let size = samples.len() as u32 * 2;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend(1_u16.to_le_bytes()); // PCM
        wav.extend(1_u16.to_le_bytes()); // mono
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend(2_u16.to_le_bytes());
        wav.extend(16_u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(size.to_le_bytes());
        wav.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        wav
    })
}

pub fn play_chime() {
    let wav = chime();
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        // SAFETY: the sound lives for the whole program, so it outlasts playback.
        unsafe { PlaySoundW(wav.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
    #[cfg(not(windows))]
    let _ = wav;
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_chime_is_a_soft_valid_sound() {
        let wav = super::chime();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
        let loudest = wav[44..].chunks(2).map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).max().unwrap();
        assert!((3_000..12_000).contains(&loudest), "{loudest}");
        if let Ok(path) = std::env::var("SAVE_CHIME") {
            std::fs::write(path, wav).unwrap();
        }
    }
}
