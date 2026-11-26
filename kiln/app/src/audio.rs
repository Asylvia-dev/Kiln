//! Sound: our own small mixer on Windows' waveOut (winmm, linked from the toolchain's own import
//! library, so nothing to install). One thread keeps a few short buffers queued and mixes voices
//! into them: Skyrim's own WAV files from the player's install, resampled, gained and panned.
//! Latency is about 60 ms; a WASAPI path can replace this later without changing callers.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// A decoded sound: mono samples in -1..1 at its own rate.
#[derive(Clone)]
pub struct Sound {
    pub rate: u32,
    pub samples: Arc<Vec<f32>>,
}

impl Sound {
    /// PCM WAV (8 or 16 bit, mono or stereo, mixed down to mono). None for anything else.
    pub fn from_wav(b: &[u8]) -> Option<Sound> {
        if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return None;
        }
        let (mut p, mut fmt, mut data) = (12usize, None, None);
        while p + 8 <= b.len() {
            let id = &b[p..p + 4];
            let n = u32::from_le_bytes(b[p + 4..p + 8].try_into().ok()?) as usize;
            let body = b.get(p + 8..(p + 8 + n).min(b.len()))?;
            match id {
                b"fmt " if n >= 16 => {
                    let u16_at = |o: usize| u16::from_le_bytes([body[o], body[o + 1]]);
                    fmt = Some((u16_at(0), u16_at(2), u32::from_le_bytes(body[4..8].try_into().ok()?), u16_at(14)));
                }
                b"data" => data = Some(body),
                _ => {}
            }
            p += 8 + n + (n & 1);
        }
        let ((tag, channels, rate, bits), data) = (fmt?, data?);
        if tag != 1 || channels == 0 || !(bits == 8 || bits == 16) {
            return None;
        }
        let ch = channels as usize;
        let samples: Vec<f32> = if bits == 16 {
            data.chunks_exact(2 * ch).map(|f| (0..ch).map(|c| i16::from_le_bytes([f[2 * c], f[2 * c + 1]]) as f32 / 32768.0).sum::<f32>() / ch as f32).collect()
        } else {
            data.chunks_exact(ch).map(|f| f.iter().map(|&s| (s as f32 - 128.0) / 128.0).sum::<f32>() / ch as f32).collect()
        };
        Some(Sound { rate, samples: Arc::new(samples) })
    }
}

struct Voice {
    s: Sound,
    pos: f64,
    step: f64,
    gain: (f32, f32),
}

enum Cmd {
    Play(Sound, f32, f32, f32),
}

/// The output device. Dropping it stops the sound thread.
pub struct Audio {
    tx: Sender<Cmd>,
    /// Buffers the device has played and we refilled (proves sound is flowing).
    pub played: Arc<std::sync::atomic::AtomicUsize>,
}

const RATE: u32 = 48_000;
const FRAMES: usize = 960; // 20 ms per buffer
const BUFFERS: usize = 3;

#[allow(non_snake_case, clippy::upper_case_acronyms)]
mod ffi {
    #[repr(C, packed(2))]
    pub struct WAVEFORMATEX {
        pub wFormatTag: u16,
        pub nChannels: u16,
        pub nSamplesPerSec: u32,
        pub nAvgBytesPerSec: u32,
        pub nBlockAlign: u16,
        pub wBitsPerSample: u16,
        pub cbSize: u16,
    }
    #[repr(C)]
    pub struct WAVEHDR {
        pub lpData: *mut i8,
        pub dwBufferLength: u32,
        pub dwBytesRecorded: u32,
        pub dwUser: usize,
        pub dwFlags: u32,
        pub dwLoops: u32,
        pub lpNext: *mut WAVEHDR,
        pub reserved: usize,
    }
    pub const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
    pub const WHDR_DONE: u32 = 1;
    #[link(name = "winmm")]
    extern "system" {
        pub fn waveOutOpen(h: *mut isize, dev: u32, fmt: *const WAVEFORMATEX, cb: usize, inst: usize, flags: u32) -> u32;
        pub fn waveOutPrepareHeader(h: isize, hdr: *mut WAVEHDR, size: u32) -> u32;
        pub fn waveOutUnprepareHeader(h: isize, hdr: *mut WAVEHDR, size: u32) -> u32;
        pub fn waveOutWrite(h: isize, hdr: *mut WAVEHDR, size: u32) -> u32;
        pub fn waveOutReset(h: isize) -> u32;
        pub fn waveOutClose(h: isize) -> u32;
    }
}

impl Audio {
    /// Opens the default output. None (and a note) if there is no device.
    pub fn start() -> Option<Audio> {
        let (tx, rx) = channel();
        let (ok_tx, ok_rx) = channel();
        let played = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p2 = played.clone();
        std::thread::Builder::new().name("kiln-audio".into()).spawn(move || run(rx, ok_tx, p2)).ok()?;
        match ok_rx.recv() {
            Ok(Ok(())) => Some(Audio { tx, played }),
            Ok(Err(e)) => {
                eprintln!("kiln: no sound: {e}");
                None
            }
            Err(_) => {
                eprintln!("kiln: no sound: the sound thread stopped");
                None
            }
        }
    }

    /// Plays a sound: gain 0..1, pitch as a speed ratio, pan -1 (left) to 1 (right).
    pub fn play(&self, s: &Sound, gain: f32, pitch: f32, pan: f32) {
        let _ = self.tx.send(Cmd::Play(s.clone(), gain, pitch, pan));
    }
}

fn run(rx: Receiver<Cmd>, ok: Sender<Result<(), String>>, played: Arc<std::sync::atomic::AtomicUsize>) {
    use ffi::*;
    let fmt = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
    let mut h: isize = 0;
    // SAFETY: plain winmm call with a valid format and an out-pointer to a local.
    let r = unsafe { waveOutOpen(&mut h, WAVE_MAPPER, &fmt, 0, 0, 0) };
    if r != 0 {
        let _ = ok.send(Err(format!("waveOutOpen failed ({r})")));
        return;
    }
    let mut bufs: Vec<Box<[i16]>> = (0..BUFFERS).map(|_| vec![0i16; FRAMES * 2].into_boxed_slice()).collect();
    let mut hdrs: Vec<Box<WAVEHDR>> = bufs.iter_mut().map(|b| Box::new(WAVEHDR { lpData: b.as_mut_ptr() as *mut i8, dwBufferLength: (FRAMES * 4) as u32, dwBytesRecorded: 0, dwUser: 0, dwFlags: 0, dwLoops: 0, lpNext: std::ptr::null_mut(), reserved: 0 })).collect();
    let hsize = std::mem::size_of::<WAVEHDR>() as u32;
    for hd in hdrs.iter_mut() {
        // SAFETY: header and buffer are boxed, so they stay put until unprepared below.
        unsafe {
            waveOutPrepareHeader(h, &mut **hd, hsize);
            waveOutWrite(h, &mut **hd, hsize);
        }
    }
    let _ = ok.send(Ok(()));
    let mut voices: Vec<Voice> = Vec::new();
    let mut mix = vec![0f32; FRAMES * 2];
    'run: loop {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Play(s, gain, pitch, pan)) => {
                    let step = s.rate as f64 / RATE as f64 * pitch.max(0.1) as f64;
                    // Equal-power pan.
                    let a = (pan.clamp(-1.0, 1.0) + 1.0) * core::f32::consts::FRAC_PI_4;
                    voices.push(Voice { s, pos: 0.0, step, gain: (gain * a.cos(), gain * a.sin()) });
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break 'run,
            }
        }
        let mut wrote = false;
        for (k, hd) in hdrs.iter_mut().enumerate() {
            // The device sets DONE when it has played a buffer; refill and queue it again.
            let done = unsafe { std::ptr::read_volatile(&hd.dwFlags) } & WHDR_DONE != 0;
            if !done {
                continue;
            }
            mix.iter_mut().for_each(|m| *m = 0.0);
            for v in voices.iter_mut() {
                let src = &v.s.samples;
                for f in 0..FRAMES {
                    let i = v.pos as usize;
                    if i + 1 >= src.len() {
                        v.pos = src.len() as f64;
                        break;
                    }
                    let t = (v.pos - i as f64) as f32;
                    let x = src[i] + (src[i + 1] - src[i]) * t;
                    mix[2 * f] += x * v.gain.0;
                    mix[2 * f + 1] += x * v.gain.1;
                    v.pos += v.step;
                }
            }
            voices.retain(|v| (v.pos as usize) + 1 < v.s.samples.len());
            for (o, m) in bufs[k].iter_mut().zip(&mix) {
                // Soft clip so stacked hits don't crack.
                *o = ((m / (1.0 + m.abs() * 0.3)).clamp(-1.0, 1.0) * 32767.0) as i16;
            }
            hd.dwFlags &= !WHDR_DONE;
            // SAFETY: the header is prepared and its buffer boxed.
            unsafe { waveOutWrite(h, &mut **hd, hsize) };
            played.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            wrote = true;
        }
        if !wrote {
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    // SAFETY: stop playback, then release the headers before the buffers drop.
    unsafe {
        waveOutReset(h);
        for hd in hdrs.iter_mut() {
            waveOutUnprepareHeader(h, &mut **hd, hsize);
        }
        waveOutClose(h);
    }
}

/// The fight's sounds, from the player's install.
pub struct Sounds {
    pub swing: Vec<Sound>,
    pub swing_heavy: Vec<Sound>,
    pub flesh: Vec<Sound>,
    pub armor: Vec<Sound>,
}

impl Sounds {
    pub fn load(arch: &kiln_formats::bsa::Archives) -> Sounds {
        let set = |pat: &str, n: usize| -> Vec<Sound> { (1..=n).filter_map(|i| arch.read(&pat.replace("{}", &format!("{i:02}"))).ok().flatten()).filter_map(|b| Sound::from_wav(&b)).collect() };
        Sounds {
            swing: set(r"sound\fx\wpn\swing\blade\medium\fx_swing_blade_medium_{}.wav", 4),
            swing_heavy: set(r"sound\fx\wpn\swing\blade2hand\fx_swing_blade2hand_{}.wav", 3),
            flesh: set(r"sound\fx\wpn\impact\blade\flesh\wpn_impact_blade_flesh_{}.wav", 3),
            armor: set(r"sound\fx\wpn\impact\blade\armor\wpn_hit_blade_{}.wav", 4),
        }
    }
    pub fn count(&self) -> usize {
        self.swing.len() + self.swing_heavy.len() + self.flesh.len() + self.armor.len()
    }
}
