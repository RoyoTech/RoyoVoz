use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
pub const WAVE_BARS: usize = 11;

/// Shared lock-free-friendly audio level state for the minimalist floating pill.
#[derive(Debug, Default)]
pub struct AudioLevels {
    pub rms_milli: std::sync::atomic::AtomicU32,
    bars: Mutex<[f32; WAVE_BARS]>,
    pub has_signal: AtomicBool,
}

impl AudioLevels {
    pub fn update(&self, samples_16k: &[f32]) {
        if samples_16k.is_empty() {
            return;
        }
        let sum_sq: f32 = samples_16k.iter().map(|s| s * s).sum();
        let rms = (sum_sq / samples_16k.len() as f32).sqrt();
        // Amplify gently so natural conversational speech (~0.02..0.25 RMS) looks responsive and alive.
        let norm_rms = (rms * 5.2).clamp(0.0, 1.0);
        self.rms_milli
            .store((norm_rms * 1000.0) as u32, Ordering::Relaxed);
        self.has_signal.store(rms > 0.008, Ordering::Relaxed);

        let mut next = [0.0f32; WAVE_BARS];
        let chunk = (samples_16k.len() / WAVE_BARS).max(1);
        for (i, bar) in next.iter_mut().enumerate() {
            let start = (i * chunk).min(samples_16k.len());
            let end = (start + chunk).min(samples_16k.len());
            if start < end {
                let s = &samples_16k[start..end];
                let e: f32 = (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
                *bar = (e * 6.0).clamp(0.0, 1.0);
            }
        }
        // Blend smoothly with symmetric weighting for a calm, refined capsule aesthetic.
        if let Ok(mut guard) = self.bars.lock() {
            for i in 0..WAVE_BARS {
                let center_dist = ((i as f32) - (WAVE_BARS as f32 - 1.0) / 2.0).abs()
                    / ((WAVE_BARS as f32 - 1.0) / 2.0);
                let envelope = 1.0 - 0.35 * center_dist;
                let target = (next[i] * 0.65 + norm_rms * 0.35) * envelope;
                let prev = guard[i];
                // Fast attack, smooth decay.
                let alpha = if target > prev { 0.55 } else { 0.22 };
                guard[i] = prev + (target - prev) * alpha;
            }
        }
    }

    pub fn decay_to_idle(&self) {
        self.rms_milli.store(0, Ordering::Relaxed);
        self.has_signal.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = self.bars.lock() {
            for b in guard.iter_mut() {
                *b = 0.0;
            }
        }
    }

    pub fn snapshot(&self) -> [f32; WAVE_BARS] {
        self.bars.lock().map(|g| *g).unwrap_or([0.0; WAVE_BARS])
    }

    pub fn rms(&self) -> f32 {
        self.rms_milli.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

/// Enumerates human-readable input device names available via WASAPI.
pub fn list_microphones() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for dev in devices {
        if let Ok(desc) = dev.description() {
            names.push(desc.name().to_string());
        }
    }
    names
}

fn pick_device(preferred_name: Option<&str>) -> Result<Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred_name.filter(|s| !s.trim().is_empty()) {
        if let Ok(devices) = host.input_devices() {
            for dev in devices {
                if let Ok(desc) = dev.description()
                    && desc.name().eq_ignore_ascii_case(target.trim())
                {
                    return Ok(dev);
                }
            }
        }
        log::warn!("Preferred microphone '{target}' not found; falling back to default");
    }
    host.default_input_device()
        .ok_or_else(|| anyhow!("No se encontró ningún micrófono activo en Windows"))
}

/// Active microphone capture stream that resamples any native WASAPI format to mono 16 kHz `f32`.
pub struct MicCapture {
    stream: Stream,
    buffer: Arc<Mutex<VecDeque<f32>>>,
    pub levels: Arc<AudioLevels>,
    pub device_name: String,
    pub input_sample_rate: u32,
}

impl MicCapture {
    pub fn start(preferred_device: Option<&str>, levels: Arc<AudioLevels>) -> Result<Self> {
        let device = pick_device(preferred_device)?;
        let device_name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "Micrófono predeterminado".to_string());

        let supported = device
            .default_input_config()
            .context("reading default microphone configuration")?;
        let input_sample_rate = supported.sample_rate();
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();

        let buffer = Arc::new(Mutex::new(VecDeque::with_capacity(TARGET_SAMPLE_RATE as usize * 2)));
        let buf_cb = Arc::clone(&buffer);
        let lvl_cb = Arc::clone(&levels);

        let err_fn = |err| log::error!("Audio capture stream error: {err}");
        let resampler = Arc::new(Mutex::new(LinearResampler::new(
            input_sample_rate,
            TARGET_SAMPLE_RATE,
        )));

        let stream = match sample_format {
            SampleFormat::F32 => {
                let rs = Arc::clone(&resampler);
                device.build_input_stream(
                    config.clone(),
                    move |data: &[f32], _| {
                        push_interleaved(data, channels, |s| s, &rs, &buf_cb, &lvl_cb);
                    },
                    err_fn,
                    None,
                )?
            }
            SampleFormat::I16 => {
                let rs = Arc::clone(&resampler);
                device.build_input_stream(
                    config.clone(),
                    move |data: &[i16], _| {
                        push_interleaved(
                            data,
                            channels,
                            |s| s as f32 / i16::MAX as f32,
                            &rs,
                            &buf_cb,
                            &lvl_cb,
                        );
                    },
                    err_fn,
                    None,
                )?
            }
            SampleFormat::I32 => {
                let rs = Arc::clone(&resampler);
                device.build_input_stream(
                    config.clone(),
                    move |data: &[i32], _| {
                        push_interleaved(
                            data,
                            channels,
                            |s| (s as f64 / i32::MAX as f64) as f32,
                            &rs,
                            &buf_cb,
                            &lvl_cb,
                        );
                    },
                    err_fn,
                    None,
                )?
            }
            SampleFormat::U16 => {
                let rs = Arc::clone(&resampler);
                device.build_input_stream(
                    config.clone(),
                    move |data: &[u16], _| {
                        push_interleaved(
                            data,
                            channels,
                            |s| (s as f32 - 32768.0) / 32768.0,
                            &rs,
                            &buf_cb,
                            &lvl_cb,
                        );
                    },
                    err_fn,
                    None,
                )?
            }
            SampleFormat::U8 => {
                let rs = Arc::clone(&resampler);
                device.build_input_stream(
                    config.clone(),
                    move |data: &[u8], _| {
                        push_interleaved(
                            data,
                            channels,
                            |s| (s as f32 - 128.0) / 128.0,
                            &rs,
                            &buf_cb,
                            &lvl_cb,
                        );
                    },
                    err_fn,
                    None,
                )?
            }
            other => return Err(anyhow!("Formato de audio no soportado: {other:?}")),
        };
        log::info!(
            "MicCapture started: device='{}' rate={}Hz ch={} fmt={:?}",
            device_name,
            input_sample_rate,
            channels,
            sample_format
        );

        stream.play().context("starting microphone stream")?;

        Ok(Self {
            stream,
            buffer,
            levels,
            device_name,
            input_sample_rate,
        })
    }

    /// Drains all buffered 16 kHz mono samples produced since the last call.
    pub fn drain_samples(&self) -> Vec<f32> {
        let Ok(mut guard) = self.buffer.lock() else {
            return Vec::new();
        };
        guard.drain(..).collect()
    }

    pub fn stop(self) {
        let _ = self.stream.pause();
        self.levels.decay_to_idle();
        drop(self.stream);
    }
}

fn push_interleaved<T: Copy>(
    data: &[T],
    channels: usize,
    to_f32: impl Fn(T) -> f32,
    resampler: &Mutex<LinearResampler>,
    buffer: &Mutex<VecDeque<f32>>,
    levels: &AudioLevels,
) {
    if channels == 0 || data.is_empty() {
        return;
    }
    let frames = data.len() / channels;
    let mut mono = Vec::with_capacity(frames);
    for frame in data.chunks_exact(channels) {
        let mut sum = 0.0f32;
        for &ch in frame {
            sum += to_f32(ch);
        }
        mono.push((sum / channels as f32).clamp(-1.0, 1.0));
    }

    let out = if let Ok(mut rs) = resampler.lock() {
        rs.process(&mono)
    } else {
        return;
    };

    if !out.is_empty() {
        levels.update(&out);
        if let Ok(mut buf) = buffer.lock() {
            // Cap buffer at 15 seconds so memory stays bounded even if ASR stalls momentarily.
            let max_len = TARGET_SAMPLE_RATE as usize * 15;
            if buf.len() + out.len() > max_len {
                let drop_n = ((buf.len() + out.len()) - max_len).min(buf.len());
                buf.drain(..drop_n);
            }
            buf.extend(out);
        }
    }
}

/// Lightweight streaming linear resampler from `src_rate` to `dst_rate`.
/// Good anti-aliasing behavior for speech bandwidth (typically 48 kHz -> 16 kHz = 3:1 box filter + interp).
struct LinearResampler {
    src_rate: f64,
    dst_rate: f64,
    phase: f64,
    prev: f32,
}

impl LinearResampler {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(1) as f64,
            dst_rate: dst_rate.max(1) as f64,
            phase: 0.0,
            prev: 0.0,
        }
    }

    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if (self.src_rate - self.dst_rate).abs() < 1.0 {
            self.prev = *input.last().unwrap_or(&0.0);
            return input.to_vec();
        }

        let step = self.src_rate / self.dst_rate;
        let est = ((input.len() as f64) / step).ceil() as usize + 2;
        let mut out = Vec::with_capacity(est);

        // Simple box averaging when downsampling by >= 2x reduces high-frequency aliasing.
        let use_box = step >= 2.0;
        let half_win = if use_box { (step * 0.5).floor() as isize } else { 0 };

        let len = input.len() as f64;
        while self.phase < len {
            if use_box {
                let center = self.phase.floor() as isize;
                let mut acc = 0.0f32;
                let mut cnt = 0.0f32;
                for k in (center - half_win)..=(center + half_win) {
                    let v = if k < 0 {
                        self.prev
                    } else if (k as usize) < input.len() {
                        input[k as usize]
                    } else {
                        continue;
                    };
                    acc += v;
                    cnt += 1.0;
                }
                out.push(if cnt > 0.0 { acc / cnt } else { 0.0 });
            } else {
                let idx = self.phase.floor() as isize;
                let frac = (self.phase - idx as f64) as f32;
                let a = if idx < 0 { self.prev } else { input[idx as usize] };
                let b = if idx + 1 >= input.len() as isize {
                    input[input.len() - 1]
                } else {
                    input[(idx + 1) as usize]
                };
                out.push(a + (b - a) * frac);
            }
            self.phase += step;
        }
        self.phase -= len;
        self.prev = *input.last().unwrap_or(&0.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_48k_to_16k_yields_expected_length() {
        let mut rs = LinearResampler::new(48_000, 16_000);
        let input = vec![0.5f32; 4800]; // 100ms at 48kHz
        let out = rs.process(&input);
        assert!((out.len() as i32 - 1600).abs() <= 2);
        assert!((out[100] - 0.5).abs() < 0.01);
    }

    #[test]
    fn levels_react_to_signal_and_decay() {
        let lvl = AudioLevels::default();
        lvl.update(&vec![0.2f32; 1600]);
        assert!(lvl.rms() > 0.5);
        assert!(lvl.has_signal.load(Ordering::Relaxed));
        lvl.decay_to_idle();
        assert_eq!(lvl.rms(), 0.0);
    }
}
