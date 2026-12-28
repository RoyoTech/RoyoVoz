use std::sync::OnceLock;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundCue {
    Start,
    Stop,
    Cancel,
}

static START_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static STOP_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static CANCEL_WAV: OnceLock<Vec<u8>> = OnceLock::new();

/// Plays a subtle synthesized chime completely in memory (zero audio files on disk).
pub fn play_cue(cue: SoundCue, enabled: bool) {
    if !enabled {
        return;
    }
    let wav = match cue {
        SoundCue::Start => START_WAV.get_or_init(|| synth_chime(&[(587.3, 0.045, 0.14), (880.0, 0.075, 0.16)])),
        SoundCue::Stop => STOP_WAV.get_or_init(|| synth_chime(&[(698.5, 0.045, 0.13), (523.3, 0.085, 0.13)])),
        SoundCue::Cancel => CANCEL_WAV.get_or_init(|| synth_chime(&[(392.0, 0.06, 0.12), (293.7, 0.09, 0.11)])),
    };
    unsafe {
        PlaySoundW(
            wav.as_ptr() as *const u16,
            core::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

fn synth_chime(notes: &[(f32, f32, f32)]) -> Vec<u8> {
    let sr: u32 = 22_050;
    let mut pcm: Vec<i16> = Vec::new();
    for &(freq, dur_s, amp) in notes {
        let n = (sr as f32 * dur_s) as usize;
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let env = (i as f32 / 80.0).min(1.0) * (1.0 - (i as f32 / n as f32)).powf(1.4);
            let sample = (2.0 * core::f32::consts::PI * freq * t).sin() * amp * env;
            pcm.push((sample * i16::MAX as f32) as i16);
        }
    }
    let data_bytes = (pcm.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sr.to_le_bytes());
    wav.extend_from_slice(&(sr * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in pcm {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}
