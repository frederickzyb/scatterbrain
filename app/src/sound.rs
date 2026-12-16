//! Completion sounds: one glockenspiel note per step and a whole chord for a
//! run of completions or a cleared card. Each topic gets its own chord from
//! one key, so notes from different cards still fit together. The bar is
//! synthesised in memory and each sound gets its own waveOut stream, so a new
//! note never cuts off one that is still ringing. Nothing runs between plays.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite, HWAVEOUT, WAVEFORMATEX, WAVEHDR, WAVERR_STILLPLAYING, WAVE_MAPPER,
    WHDR_BEGINLOOP, WHDR_ENDLOOP,
};

const RATE: u32 = 44_100;
/// G5, the lowest root; chords sit between G5 and about G#7, the sounding
/// range of a glockenspiel.
const BASE_HZ: f32 = 783.99;
/// Chords on the major scale degrees I, ii, IV, V and vi: root in semitones
/// above the key, then the chord tones as ninth chords.
const DEGREES: [(u32, [u32; 5]); 5] = [
    (0, [0, 4, 7, 11, 14]),
    (2, [0, 3, 7, 10, 14]),
    (5, [0, 4, 7, 11, 14]),
    (7, [0, 4, 7, 10, 14]),
    (9, [0, 3, 7, 10, 14]),
];
pub const DEGREE_COUNT: usize = DEGREES.len();
/// Vibration modes of a free bar relative to the fundamental, with their
/// level and decay time in seconds; the upper ones give the metallic strike.
const MODES: [(f32, f32, f32); 4] = [
    (1.0, 1.0, 0.9),
    (2.756, 0.35, 0.18),
    (5.404, 0.18, 0.06),
    (8.933, 0.08, 0.03),
];

/// The tones of scale degree `degree` in key `key` (0 is G, counted in semitones).
pub fn chord_tones(key: u32, degree: usize) -> Vec<f32> {
    let (root, shape) = DEGREES[degree % DEGREES.len()];
    let root = (key + root) % 12;
    shape
        .iter()
        .map(|s| BASE_HZ * 2f32.powf((root + s) as f32 / 12.0))
        .collect()
}

/// One tone of `tones`, counting round them. `volume` 0 to 1.
pub fn note(tones: &[f32], i: usize, volume: f32) {
    play(vec![(tones[i % tones.len()], 0.0)], volume);
}

/// All of `tones` struck upward in quick succession.
pub fn chord(tones: &[f32], volume: f32) {
    let strikes = tones
        .iter()
        .enumerate()
        .map(|(i, &f)| (f, i as f32 * 0.035))
        .collect();
    play(strikes, volume);
}

/// One waveOut stream; dropping it stops the sound and closes the device.
struct Stream {
    out: HWAVEOUT,
    samples: Vec<i16>,
    header: Box<WAVEHDR>,
}

const HEADER_SIZE: u32 = std::mem::size_of::<WAVEHDR>() as u32;

impl Stream {
    fn open() -> Option<Stream> {
        let format = WAVEFORMATEX {
            wFormatTag: 1, // PCM
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut out: HWAVEOUT = std::ptr::null_mut();
        let ok = unsafe { waveOutOpen(&mut out, WAVE_MAPPER, &format, 0, 0, 0) == 0 };
        ok.then(|| Stream {
            out,
            samples: Vec::new(),
            header: Box::new(unsafe { std::mem::zeroed() }),
        })
    }

    fn start(&mut self, samples: Vec<i16>, loops: u32) {
        self.samples = samples;
        self.header.lpData = self.samples.as_mut_ptr() as *mut u8;
        self.header.dwBufferLength = (self.samples.len() * 2) as u32;
        unsafe {
            if waveOutPrepareHeader(self.out, &mut *self.header, HEADER_SIZE) == 0 {
                if loops > 1 {
                    self.header.dwFlags |= WHDR_BEGINLOOP | WHDR_ENDLOOP;
                    self.header.dwLoops = loops;
                }
                waveOutWrite(self.out, &mut *self.header, HEADER_SIZE);
            }
        }
    }

    // sleeps while the sound plays; the device may lag the clock a little, so it
    // gets up to a second more
    fn finish(&mut self) {
        let secs = self.samples.len() as f32 / RATE as f32;
        std::thread::sleep(Duration::from_secs_f32(secs + 0.1));
        for _ in 0..20 {
            let r = unsafe { waveOutUnprepareHeader(self.out, &mut *self.header, HEADER_SIZE) };
            if r != WAVERR_STILLPLAYING {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // reset first, so the buffer is never freed while still being read
        unsafe {
            waveOutReset(self.out);
            waveOutUnprepareHeader(self.out, &mut *self.header, HEADER_SIZE);
            waveOutClose(self.out);
        }
    }
}

static AWAKE_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Wake the sound device when a step is pressed, so the note that may follow
/// starts on time; a sleeping device takes up to seconds to open. Silence
/// plays for five seconds after the last press and then the device is let go.
pub fn wake() {
    let until = Instant::now() + Duration::from_secs(5);
    if AWAKE_UNTIL.lock().unwrap().replace(until).is_some() {
        return; // the running thread sees the later time
    }
    std::thread::spawn(|| {
        let mut stream = Stream::open();
        if let Some(s) = &mut stream {
            s.start(vec![0; RATE as usize], u32::MAX);
        }
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let mut until = AWAKE_UNTIL.lock().unwrap();
            if until.is_none_or(|t| t <= Instant::now()) {
                *until = None;
                break;
            }
        }
    });
}

/// Counts the sounds asked for, so a late one knows whether it is the newest.
static ASKED: AtomicU64 = AtomicU64::new(0);

// When the device or the PC stalls, the notes waiting behind it would all
// start at once; only the newest of them is still worth hearing.
fn stale(late: Duration, newest: bool) -> bool {
    !newest && late > Duration::from_millis(200)
}

// Synthesis takes a few ms for a chord, so it runs on a short-lived thread
// that sleeps while the sound plays and closes its stream afterwards.
fn play(strikes: Vec<(f32, f32)>, volume: f32) {
    let asked = Instant::now();
    let number = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        let samples = render(&strikes, volume);
        let Some(mut stream) = Stream::open() else {
            return;
        };
        let late = asked.elapsed();
        let skip = stale(late, ASKED.load(Ordering::Relaxed) == number);
        crate::trace(|| format!("sound {number} late={} skip={skip}", late.as_millis()));
        if !skip {
            stream.start(samples, 1);
            stream.finish();
        }
    });
}

// `strikes` are (frequency, start in seconds). Returns 16 bit mono samples.
fn render(strikes: &[(f32, f32)], volume: f32) -> Vec<i16> {
    let last = strikes.iter().map(|s| s.1).fold(0.0, f32::max);
    let n = ((last + 2.2) * RATE as f32) as usize;
    let mut mix = vec![0.0f32; n];
    for &(f, start) in strikes {
        let s0 = (start * RATE as f32) as usize;
        // modes above 20 kHz would fold back as audible noise
        let modes: Vec<_> = MODES.iter().filter(|m| f * m.0 < 20_000.0).collect();
        for (k, m) in mix[s0..].iter_mut().enumerate() {
            let t = k as f32 / RATE as f32;
            let attack = (t / 0.002).min(1.0);
            let w = std::f32::consts::TAU * f * t;
            let v: f32 = modes
                .iter()
                .map(|&&(r, a, d)| a * (-t / d).exp() * (w * r).sin())
                .sum();
            *m += attack * v;
        }
    }
    // the same loudness for one note or the chord, then the volume setting
    let peak = mix.iter().fold(0.0f32, |p, v| p.max(v.abs())).max(1e-6);
    let gain = 0.49 * volume / peak;
    // fade the last 60 ms so the cut-off tail does not click
    let fade = (0.06 * RATE as f32) as usize;
    for (k, v) in mix[n - fade..].iter_mut().enumerate() {
        *v *= 1.0 - k as f32 / fade as f32;
    }
    mix.iter().map(|v| (v * gain * 32767.0) as i16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_sound_is_not_clipped_and_scales_with_volume() {
        let one = render(&[(1046.5, 0.0)], 1.0);
        let peak = one.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((15_500..=16_500).contains(&peak), "peak {peak}");
        let strikes: Vec<_> = chord_tones(11, 3).iter().map(|&f| (f, 0.1)).collect();
        assert!(render(&strikes, 1.0).len() > one.len());
        assert!(render(&[(1046.5, 0.0)], 0.0).iter().all(|&s| s == 0));
    }

    #[test]
    fn only_the_newest_late_sound_plays() {
        let ms = Duration::from_millis;
        assert!(stale(ms(900), false));
        assert!(!stale(ms(900), true));
        assert!(!stale(ms(40), false), "notes on time ring over each other");
    }

    #[test]
    fn chords_stay_in_the_glockenspiel_range() {
        for key in 0..12 {
            for degree in 0..DEGREE_COUNT {
                let t = chord_tones(key, degree);
                assert_eq!(t.len(), 5);
                assert!(t.windows(2).all(|w| w[1] > w[0]));
                assert!(t[0] >= 783.0 && t[4] < 3_400.0, "{key} {degree} {t:?}");
            }
        }
        // key 5 (C), degree I is C E G B D
        let c = chord_tones(5, 0);
        assert!((c[0] - 1046.5).abs() < 0.5, "{c:?}");
    }
}
