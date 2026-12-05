//! Three small bundled sounds, played with the winmm PlaySound call. Pitch
//! and volume are applied by resampling and scaling the PCM data in memory,
//! so no audio framework is needed and nothing runs between plays.

use std::cell::RefCell;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

#[derive(Clone, Copy)]
pub enum Sound {
    Tick,
    Pop,
    Clear,
}

const TICK: &[u8] = include_bytes!("../assets/sounds/tick.wav");
const POP: &[u8] = include_bytes!("../assets/sounds/pop.wav");
const CLEAR: &[u8] = include_bytes!("../assets/sounds/clear.wav");

thread_local! {
    // PlaySound reads the buffer while it plays, so the last one is kept alive
    static PLAYING: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// `pitch` 1.0 is as recorded, `volume` 0 to 1. A new sound replaces one
/// that is still playing.
pub fn play(s: Sound, pitch: f32, volume: f32) {
    let src = match s {
        Sound::Tick => TICK,
        Sound::Pop => POP,
        Sound::Clear => CLEAR,
    };
    let wav = render(src, pitch, volume);
    PLAYING.with(|p| {
        let old = std::mem::replace(&mut *p.borrow_mut(), wav);
        let ptr = p.borrow().as_ptr();
        unsafe {
            PlaySoundW(
                ptr as *const u16,
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        };
        drop(old);
    });
}

// The files are canonical 44 byte header, 16 bit mono PCM.
fn render(src: &[u8], pitch: f32, volume: f32) -> Vec<u8> {
    let data = &src[44..];
    let n = data.len() / 2;
    let sample = |i: usize| i16::from_le_bytes([data[2 * i], data[2 * i + 1]]) as f32;
    let out_n = (n as f32 / pitch) as usize;
    let mut wav = Vec::with_capacity(44 + out_n * 2);
    wav.extend_from_slice(&src[..44]);
    for i in 0..out_n {
        let pos = i as f32 * pitch;
        let j = (pos as usize).min(n - 1);
        let f = pos - j as f32;
        let v = (sample(j) + (sample((j + 1).min(n - 1)) - sample(j)) * f) * volume;
        wav.extend_from_slice(&(v as i16).to_le_bytes());
    }
    let body = (out_n * 2) as u32;
    wav[4..8].copy_from_slice(&(36 + body).to_le_bytes());
    wav[40..44].copy_from_slice(&body.to_le_bytes());
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_the_header_consistent() {
        let wav = render(POP, 1.05, 0.5);
        let body = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + body);
        let expected = ((POP.len() - 44) as f32 / 2.0 / 1.05) as usize * 2;
        assert_eq!(body, expected, "higher pitch is shorter");
        assert_eq!(&wav[..4], b"RIFF");
    }
}
