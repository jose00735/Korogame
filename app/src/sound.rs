//! Menu sounds: recordings from the player's own console, or a skin's own. Without them, silence.
use korogame_core::{store::Store, xbox};
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const RATE: f32 = 48000.0;
/// Left and right in turn.
type Sound = Arc<Vec<f32>>;

pub struct Sounds {
    ready: Mutex<HashMap<String, Option<Sound>>>,
    play: Mutex<Sender<(Sound, f32)>>,
}

impl Default for Sounds {
    fn default() -> Sounds {
        let (send, receive) = channel();
        std::thread::spawn(move || speaker(receive));
        Sounds { ready: Mutex::default(), play: Mutex::new(send) }
    }
}
impl Sounds {
    /// After the choice changed.
    pub fn forget(&self) {
        self.ready.lock().unwrap().clear();
    }
    /// Chosen by the player, then from `data/original`, then the skin's own.
    pub fn play(&self, store: &Store, skin: &str, name: &str, volume: u8) {
        if volume == 0 || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
            return;
        }
        if let Some(n) = name.strip_prefix("guide-") {
            let sound = self.ready.lock().unwrap().entry(name.into()).or_insert_with(|| crate::skins::original_file(store, &format!("guide/{n}.wav")).and_then(|f| wav(&f.1)).map(Arc::new)).clone();
            if let Some(s) = sound {
                let _ = self.play.lock().unwrap().send((s, if volume == 1 { 0.35 } else { 1.0 }));
            }
            return;
        }
        let chosen = xbox::chosen(store).remove(skin).unwrap_or_default();
        // "move-left" may be only "move".
        for n in [name, name.split('-').next().unwrap_or(name)] {
            let key = match chosen.get(n) {
                Some(p) if p.is_empty() => return,
                Some(p) => p.clone(),
                None => format!("{skin}/sound-{n}.wav"),
            };
            let sound = self.ready.lock().unwrap().entry(key.clone()).or_insert_with(|| {
                let own = if chosen.contains_key(n) {
                    std::fs::read(store.data.join("original").join(&key)).ok()
                } else {
                    let file = format!("sound-{n}.wav");
                    crate::skins::original_file(store, &file).or_else(|| crate::skins::file(store, &key)).map(|f| f.1)
                };
                own.and_then(|b| wav(&b)).map(Arc::new)
            }).clone();
            if let Some(s) = sound {
                let _ = self.play.lock().unwrap().send((s, if volume == 1 { 0.35 } else { 1.0 }));
                return;
            }
        }
    }
}

// ---- output, through PulseAudio's simplest interface (PipeWire answers it too)
#[repr(C)]
struct Spec { format: c_int, rate: u32, channels: u8 }
#[repr(C)]
struct Buffer { max: u32, target: u32, prebuf: u32, min: u32, fragment: u32 }
#[link(name = "pulse-simple")]
unsafe extern "C" {
    fn pa_simple_new(server: *const c_char, name: *const c_char, direction: c_int, device: *const c_char, stream: *const c_char, spec: *const Spec, map: *const c_void, buffer: *const Buffer, error: *mut c_int) -> *mut c_void;
    fn pa_simple_write(s: *mut c_void, data: *const c_void, bytes: usize, error: *mut c_int) -> c_int;
    fn pa_simple_free(s: *mut c_void);
}
const STEP: usize = 480; // 5 ms, both sides

fn speaker(new: Receiver<(Sound, f32)>) {
    let (name, stream) = (CString::new("Korogame").unwrap(), CString::new("Menu sounds").unwrap());
    let mut voices: Vec<(Sound, f32, usize)> = vec![];
    let mut out: *mut c_void = std::ptr::null_mut();
    loop {
        if voices.is_empty() {
            let Ok((s, v)) = new.recv() else { break };
            voices.push((s, v, 0));
        }
        voices.extend(new.try_iter().map(|(s, v)| (s, v, 0)));
        if out.is_null() {
            let bytes = (STEP * 4) as u32;
            let spec = Spec { format: 5, rate: RATE as u32, channels: 2 }; // 32-bit float, little endian
            let buffer = Buffer { max: u32::MAX, target: bytes * 6, prebuf: bytes, min: u32::MAX, fragment: u32::MAX };
            let mut e = 0;
            // SAFETY: every pointer is valid during the call or null where that is allowed.
            out = unsafe { pa_simple_new(std::ptr::null(), name.as_ptr(), 1, std::ptr::null(), stream.as_ptr(), &spec, std::ptr::null(), &buffer, &mut e) };
            if out.is_null() {
                eprintln!("menu sounds: no sound system (error {e})");
                voices.clear();
                continue;
            }
        }
        let mut mix = [0f32; STEP];
        for (s, volume, at) in &mut voices {
            for (m, x) in mix.iter_mut().zip(&s[*at..]) {
                *m += x * *volume;
            }
            *at += STEP;
        }
        voices.retain(|v| v.2 < v.0.len());
        mix.iter_mut().for_each(|m| *m = m.tanh()); // never harsh when many sounds meet
        let mut e = 0;
        // SAFETY: `out` is open, and the length is that of `mix`.
        if unsafe { pa_simple_write(out, mix.as_ptr().cast(), size_of_val(&mix), &mut e) } < 0 {
            // The sound system went away: connect again for the next sound.
            unsafe { pa_simple_free(out) };
            out = std::ptr::null_mut();
            voices.clear();
        }
    }
}

/// A PCM or float WAV file as 48 kHz stereo.
fn wav(b: &[u8]) -> Option<Vec<f32>> {
    let (u16_at, u32_at) = (|i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?)), |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?)));
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut format) = (12, None);
    loop {
        let (id, size) = (b.get(at..at + 4)?, u32_at(at + 4)? as usize);
        if id == b"fmt " {
            format = Some((u16_at(at + 10)? as usize, u32_at(at + 12)? as f32, u16_at(at + 22)?));
        } else if id == b"data" {
            let (channels, rate, bits) = format?;
            let data = &b[at + 8..(at + 8 + size).min(b.len())];
            let x: Vec<f32> = match bits {
                16 => data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
                32 => data.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect(),
                _ => return None,
            };
            if channels == 0 || rate < 4000.0 || x.len() < channels * 2 {
                return None;
            }
            let frames = x.len() / channels;
            return Some((0..((frames - 1) as f32 * RATE / rate) as usize).flat_map(|i| {
                let p = i as f32 * rate / RATE;
                let (n, part) = ((p as usize).min(frames - 2), p.fract());
                [0, channels.min(2) - 1].map(|c| x[n * channels + c] * (1.0 - part) + x[(n + 1) * channels + c] * part)
            }).collect());
        }
        at += 8 + size + size % 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_wav() {
        let mut f = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\xc0\x5d\0\0\x80\xbb\0\0\x02\0\x10\0data".to_vec();
        f.extend(8u32.to_le_bytes());
        for v in [0i16, 16384, 16384, 0] {
            f.extend(v.to_le_bytes());
        }
        // One side at 24 kHz becomes two sides at 48 kHz.
        let s = wav(&f).unwrap();
        assert_eq!(&s[..6], [0.0, 0.0, 0.25, 0.25, 0.5, 0.5]);
        assert!(wav(b"RIFFxxxxWAVEdata").is_none());
    }
}
