//! Completion sounds: one glockenspiel note per step, the notes taken from a
//! C major ninth chord so any order sounds consonant, and the whole chord for
//! a run of completions or a cleared card. The bar is synthesised in memory
//! and played with the winmm PlaySound call, so no audio files or framework
//! are needed and nothing runs between plays.

use std::sync::Mutex;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const RATE: u32 = 44_100;
/// C6 E6 G6 B6 D7, inside the sounding range of a glockenspiel.
const CHORD: [f32; 5] = [1046.50, 1318.51, 1567.98, 1975.53, 2349.32];
/// Vibration modes of a free bar relative to the fundamental, with their
/// level and decay time in seconds; the upper ones give the metallic strike.
const MODES: [(f32, f32, f32); 4] = [
    (1.0, 1.0, 0.9),
    (2.756, 0.35, 0.18),
    (5.404, 0.18, 0.06),
    (8.933, 0.08, 0.03),
];

// PlaySound reads the buffer while it plays, so the last two are kept alive
static PLAYING: Mutex<[Vec<u8>; 2]> = Mutex::new([Vec::new(), Vec::new()]);

/// Chord tone `i`, counting round the chord. `volume` 0 to 1.
pub fn note(i: usize, volume: f32) {
    play(vec![(CHORD[i % CHORD.len()], 0.0)], volume);
}

/// All chord tones struck upward in quick succession.
pub fn chord(volume: f32) {
    let strikes: Vec<(f32, f32)> = CHORD
        .iter()
        .enumerate()
        .map(|(i, &f)| (f, i as f32 * 0.035))
        .collect();
    play(strikes, volume);
}

// synthesis takes a few ms for the chord, so it stays off the UI thread
fn play(strikes: Vec<(f32, f32)>, volume: f32) {
    std::thread::spawn(move || {
        let wav = render(&strikes, volume);
        let Ok(mut p) = PLAYING.lock() else {
            return;
        };
        p.swap(0, 1);
        p[0] = wav;
        unsafe {
            PlaySoundW(
                p[0].as_ptr() as *const u16,
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        };
    });
}

// `strikes` are (frequency, start in seconds). Returns a 16 bit mono WAV.
fn render(strikes: &[(f32, f32)], volume: f32) -> Vec<u8> {
    let last = strikes.iter().map(|s| s.1).fold(0.0, f32::max);
    let n = ((last + 2.2) * RATE as f32) as usize;
    let mut mix = vec![0.0f32; n];
    for &(f, start) in strikes {
        let s0 = (start * RATE as f32) as usize;
        for (k, m) in mix[s0..].iter_mut().enumerate() {
            let t = k as f32 / RATE as f32;
            let attack = (t / 0.002).min(1.0);
            let w = std::f32::consts::TAU * f * t;
            let v: f32 = MODES
                .iter()
                .map(|&(r, a, d)| a * (-t / d).exp() * (w * r).sin())
                .sum();
            *m += attack * v;
        }
    }
    // the same loudness for one note or the chord, then the volume setting
    let peak = mix.iter().fold(0.0f32, |p, v| p.max(v.abs())).max(1e-6);
    let gain = 0.7 * volume / peak;
    // fade the last 60 ms so the cut-off tail does not click
    let fade = (0.06 * RATE as f32) as usize;
    for (k, v) in mix[n - fade..].iter_mut().enumerate() {
        *v *= 1.0 - k as f32 / fade as f32;
    }
    let body = (n * 2) as u32;
    let mut wav = Vec::with_capacity(44 + n * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + body).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&body.to_le_bytes());
    for v in mix {
        wav.extend_from_slice(&((v * gain * 32767.0) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_wav_is_consistent_and_not_clipped() {
        let one = render(&[(CHORD[0], 0.0)], 1.0);
        let body = u32::from_le_bytes(one[40..44].try_into().unwrap()) as usize;
        assert_eq!(one.len(), 44 + body);
        assert_eq!(&one[..4], b"RIFF");
        let peak = one[44..]
            .chunks(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs())
            .max()
            .unwrap();
        assert!((22_000..=23_000).contains(&peak), "peak {peak}");
        let strikes: Vec<_> = CHORD.iter().map(|&f| (f, 0.1)).collect();
        assert!(render(&strikes, 1.0).len() > one.len());
        assert!(render(&[(CHORD[0], 0.0)], 0.0)[44..]
            .iter()
            .all(|&b| b == 0));
    }
}
