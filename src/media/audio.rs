use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::media::codec::AUDIO_SAMPLE_RATE;

trait Conv: cpal::SizedSample + Copy + Send + 'static {
    fn to_f32(self) -> f32;
    fn from_f32(v: f32) -> Self;
}

impl Conv for f32 {
    fn to_f32(self) -> f32 {
        self
    }
    fn from_f32(v: f32) -> Self {
        v
    }
}
impl Conv for f64 {
    fn to_f32(self) -> f32 {
        self as f32
    }
    fn from_f32(v: f32) -> Self {
        v as f64
    }
}
impl Conv for i16 {
    fn to_f32(self) -> f32 {
        self as f32 / 32768.0
    }
    fn from_f32(v: f32) -> Self {
        (v.clamp(-1.0, 1.0) * 32767.0) as i16
    }
}
impl Conv for u16 {
    fn to_f32(self) -> f32 {
        (self as f32 - 32768.0) / 32768.0
    }
    fn from_f32(v: f32) -> Self {
        ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16
    }
}
impl Conv for i32 {
    fn to_f32(self) -> f32 {
        self as f32 / 2147483648.0
    }
    fn from_f32(v: f32) -> Self {
        (v.clamp(-1.0, 1.0) * 2147483647.0) as i32
    }
}
impl Conv for u32 {
    fn to_f32(self) -> f32 {
        (self as f64 / 4294967296.0 * 2.0 - 1.0) as f32
    }
    fn from_f32(v: f32) -> Self {
        ((v.clamp(-1.0, 1.0) as f64 * 0.5 + 0.5) * 4294967295.0) as u32
    }
}
impl Conv for i8 {
    fn to_f32(self) -> f32 {
        self as f32 / 128.0
    }
    fn from_f32(v: f32) -> Self {
        (v.clamp(-1.0, 1.0) * 127.0) as i8
    }
}
impl Conv for u8 {
    fn to_f32(self) -> f32 {
        (self as f32 - 128.0) / 128.0
    }
    fn from_f32(v: f32) -> Self {
        ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0) as u8
    }
}

/// 简单线性重采样器，把设备采样率转成 48 kHz。
struct StreamResampler {
    step: f64,
    pos: f64,
    prev: f32,
    has_prev: bool,
}

impl StreamResampler {
    fn new(from_rate: u32, to_rate: u32) -> Self {
        let step = if to_rate == 0 {
            1.0
        } else {
            from_rate as f64 / to_rate as f64
        };
        Self {
            step,
            pos: 0.0,
            prev: 0.0,
            has_prev: false,
        }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if (self.step - 1.0).abs() < 1e-6 {
            out.extend_from_slice(input);
            return;
        }
        for &x in input {
            if !self.has_prev {
                self.prev = x;
                self.has_prev = true;
                continue;
            }
            while self.pos <= 0.0 {
                let t = (1.0 + self.pos).clamp(0.0, 1.0) as f32;
                out.push(self.prev + (x - self.prev) * t);
                self.pos += self.step;
            }
            self.pos -= 1.0;
            self.prev = x;
        }
    }
}

/// 正在采集的麦克风。`Drop` 时停止。
pub struct AudioCapture {
    _stream: cpal::Stream,
    pub device_rate: u32,
    pub level: Arc<AtomicU32>,
}

impl AudioCapture {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

fn build_input<T: Conv>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    device_rate: u32,
    sink: Arc<dyn Fn(&[f32]) + Send + Sync>,
    level: Arc<AtomicU32>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let mut resampler = StreamResampler::new(device_rate, AUDIO_SAMPLE_RATE);
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let ch = channels.max(1);
            let mut mono = Vec::with_capacity(data.len() / ch + 1);
            for frame in data.chunks(ch) {
                let mut s = 0.0f32;
                for v in frame {
                    s += v.to_f32();
                }
                mono.push(s / ch as f32);
            }
            if mono.is_empty() {
                return;
            }
            let sum: f32 = mono.iter().map(|v| v * v).sum();
            let rms = (sum / mono.len() as f32).sqrt();
            level.store(rms.to_bits(), Ordering::Relaxed);
            let mut out = Vec::with_capacity(
                mono.len() * AUDIO_SAMPLE_RATE as usize / device_rate.max(1) as usize + 4,
            );
            resampler.process(&mono, &mut out);
            if !out.is_empty() {
                sink(&out);
            }
        },
        |err| {
            eprintln!("麦克风采集错误: {err}");
        },
        None,
    )
}

/// 打开默认麦克风并持续输出 48 kHz 单声道 f32 采样块。
pub fn start_mic_capture(
    sink: Arc<dyn Fn(&[f32]) + Send + Sync>,
) -> Result<AudioCapture, String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| "未检测到麦克风设备".to_string())?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("无法读取麦克风配置: {e}"))?;
    let sample_format = supported.sample_format();
    let device_rate = supported.sample_rate();
    let channels = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.into();
    let level = Arc::new(AtomicU32::new(0));
    let level_cb = level.clone();
    let stream = match sample_format {
        cpal::SampleFormat::F32 => build_input::<f32>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::F64 => build_input::<f64>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::I16 => build_input::<i16>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::U16 => build_input::<u16>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::I32 => build_input::<i32>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::U32 => build_input::<u32>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::I8 => build_input::<i8>(&device, &config, channels, device_rate, sink, level_cb),
        cpal::SampleFormat::U8 => build_input::<u8>(&device, &config, channels, device_rate, sink, level_cb),
        other => return Err(format!("不支持的麦克风采样格式: {other:?}")),
    }
    .map_err(|e| format!("无法打开麦克风: {e}"))?;
    stream.play().map_err(|e| format!("无法开始麦克风采集: {e}"))?;
    Ok(AudioCapture {
        _stream: stream,
        device_rate,
        level,
    })
}

fn build_output<T: Conv>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    out_rate: u32,
    channels: usize,
    ring: Arc<Mutex<VecDeque<f32>>>,
    source_rate: u32,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let step = source_rate as f64 / out_rate.max(1) as f64;
    let mut acc = 1.0f64; // 第一帧立即取出一个采样
    let mut current = 0.0f32;
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let ch = channels.max(1);
            for frame in data.chunks_mut(ch) {
                while acc >= 1.0 {
                    acc -= 1.0;
                    current = ring
                        .lock()
                        .ok()
                        .and_then(|mut q| q.pop_front())
                        .unwrap_or(0.0);
                }
                acc += step;
                let s = T::from_f32(current);
                for v in frame.iter_mut() {
                    *v = s;
                }
            }
        },
        |err| {
            eprintln!("音频播放错误: {err}");
        },
        None,
    )
}

/// 打开默认扬声器，从环形缓冲读取 48 kHz 单声道采样并播放（自动适配设备采样率与声道数）。
pub fn start_playback_output(
    ring: Arc<Mutex<VecDeque<f32>>>,
) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "未检测到音频输出设备".to_string())?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("无法读取扬声器配置: {e}"))?;
    let format = supported.sample_format();
    let out_rate = supported.sample_rate();
    let channels = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.into();
    let stream = match format {
        cpal::SampleFormat::F32 => build_output::<f32>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::F64 => build_output::<f64>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::I16 => build_output::<i16>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::U16 => build_output::<u16>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::I32 => build_output::<i32>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::U32 => build_output::<u32>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::I8 => build_output::<i8>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        cpal::SampleFormat::U8 => build_output::<u8>(&device, &config, out_rate, channels, ring.clone(), AUDIO_SAMPLE_RATE),
        other => return Err(format!("不支持的扬声器采样格式: {other:?}")),
    }
    .map_err(|e| format!("无法打开扬声器: {e}"))?;
    stream.play().map_err(|e| format!("无法开始播放音频: {e}"))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_passthrough_at_same_rate() {
        let mut r = StreamResampler::new(48_000, 48_000);
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn resampler_halves_length_when_downsampling() {
        let mut r = StreamResampler::new(96_000, 48_000);
        let input: Vec<f32> = (0..1000).map(|i| (i as f32).sin()).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert!((out.len() as i32 - 500).abs() <= 2, "len={}", out.len());
    }
}
