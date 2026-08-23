//! Notification tones for switching.
//!
//! The WAV data is generated on first use and kept in memory, so no files need
//! to be shipped or read from disk.
//!
//! `winmm.dll` is deliberately loaded from System32 at runtime rather than
//! linked statically. The loader searches the program directory first for
//! statically imported DLLs, and winmm is not among the KnownDLLs that Windows
//! pins to System32. A planted winmm.dll next to the exe would otherwise be
//! loaded.

use std::sync::OnceLock;

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::util::wide;

const SND_ASYNC: u32 = 0x0001;
const SND_NODEFAULT: u32 = 0x0002;
const SND_MEMORY: u32 = 0x0004;

type PlaySoundFn = unsafe extern "system" fn(PCWSTR, *mut core::ffi::c_void, u32) -> i32;

static PLAY_SOUND: OnceLock<Option<PlaySoundFn>> = OnceLock::new();
static TONE_ON: OnceLock<Vec<u8>> = OnceLock::new();
static TONE_OFF: OnceLock<Vec<u8>> = OnceLock::new();

const RATE: u32 = 22_050;

fn play_sound_fn() -> Option<PlaySoundFn> {
    *PLAY_SOUND.get_or_init(|| unsafe {
        let name = wide("winmm.dll");
        let module =
            LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let symbol = GetProcAddress(module, PCSTR(c"PlaySoundW".as_ptr() as *const u8))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            PlaySoundFn,
        >(symbol))
    })
}

fn make_wav(freq: f32, ms: u32) -> Vec<u8> {
    let samples = RATE * ms / 1000;
    let attack = (RATE as f32 * 0.006) as u32;
    let release = (RATE as f32 * 0.040) as u32;

    let mut pcm = Vec::with_capacity(samples as usize * 2);
    for i in 0..samples {
        let t = i as f32 / RATE as f32;
        let mut env = 1.0f32;
        if attack > 0 && i < attack {
            env = i as f32 / attack as f32;
        }
        if release > 0 && i + release > samples {
            env = env.min((samples - i) as f32 / release as f32);
        }
        let value = (t * freq * std::f32::consts::TAU).sin() * env * 0.30;
        pcm.extend_from_slice(&((value * 32000.0) as i16).to_le_bytes());
    }

    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes()); // bytes per second
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav
}

pub fn play(muted: bool) {
    let Some(play_sound) = play_sound_fn() else {
        return;
    };
    let buffer = if muted {
        TONE_OFF.get_or_init(|| make_wav(392.0, 85))
    } else {
        TONE_ON.get_or_init(|| make_wav(659.0, 85))
    };
    unsafe {
        // The buffer lives in a OnceLock and therefore for the whole runtime,
        // which is what makes asynchronous playback safe here.
        play_sound(
            PCWSTR(buffer.as_ptr() as *const u16),
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}
