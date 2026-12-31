use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kessel_video::{DecodeError, EncodedInput, VideoCodec};

use crate::media::audio::start_playback_output;
use crate::media::codec;
use crate::media::container::{self, ContainerHeader, Rec, KIND_AUDIO, KIND_VIDEO};
use crate::media::overlay::RgbaFrame;

pub struct PlaybackSession {
    pub frame: Arc<Mutex<Option<RgbaFrame>>>,
    pub position_ms: Arc<AtomicU64>,
    pub duration_ms: u64,
    pub has_video: bool,
    pub finished: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl PlaybackSession {
    pub fn stop_now(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }

    pub fn error_text(&self) -> Option<String> {
        self.error.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for PlaybackSession {
    fn drop(&mut self) {
        self.stop_now();
    }
}

fn compute_duration_ms(recs: &[Rec]) -> u64 {
    let mut end_us = 0u64;
    for r in recs {
        end_us = end_us.max(r.pts_us.saturating_add(r.dur_us));
    }
    end_us.div_ceil(1000)
}

/// 从内存中的明文容器启动回放（解密在调用方完成，明文不落盘）。
pub fn start_playback(plain: Vec<u8>) -> Result<PlaybackSession, String> {
    let (header, recs) = container::parse_all(&plain)?;
    let has_video = header.has_video();
    let duration_ms = compute_duration_ms(&recs);
    let frame: Arc<Mutex<Option<RgbaFrame>>> = Arc::new(Mutex::new(None));
    let position_ms = Arc::new(AtomicU64::new(0));
    let finished = Arc::new(AtomicBool::new(false));
    let error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let stop = Arc::new(AtomicBool::new(false));

    let f_t = frame.clone();
    let pos_t = position_ms.clone();
    let fin_t = finished.clone();
    let err_t = error.clone();
    let stop_t = stop.clone();
    let join = thread::spawn(move || {
        if let Err(e) = run_playback(&header, &recs, &f_t, &pos_t, &stop_t, &err_t, duration_ms) {
            if let Ok(mut g) = err_t.lock() {
                *g = Some(e);
            }
        }
        fin_t.store(true, Ordering::Relaxed);
    });

    Ok(PlaybackSession {
        frame,
        position_ms,
        duration_ms,
        has_video,
        finished,
        error,
        stop,
        join: Some(join),
    })
}

fn run_playback(
    header: &ContainerHeader,
    recs: &[Rec],
    frame: &Arc<Mutex<Option<RgbaFrame>>>,
    position: &Arc<AtomicU64>,
    stop: &Arc<AtomicBool>,
    error: &Arc<Mutex<Option<String>>>,
    duration_ms: u64,
) -> Result<(), String> {
    let backend = codec::create_backend()?;
    let mut video_dec = if header.has_video() {
        Some(codec::new_h264_decoder(&backend)?)
    } else {
        None
    };
    let mut audio_dec = codec::new_aac_decoder(&header.aac_asc)?;

    let ring: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::with_capacity(48_000 * 4)));
    let _output = match start_playback_output(ring.clone()) {
        Ok(s) => Some(s),
        Err(e) => {
            if let Ok(mut g) = error.lock() {
                *g = Some(format!("音频输出不可用：{e}"));
            }
            None
        }
    };

    let vrecs: Vec<&Rec> = recs.iter().filter(|r| r.kind == KIND_VIDEO).collect();
    let arecs: Vec<&Rec> = recs.iter().filter(|r| r.kind == KIND_AUDIO).collect();
    let mut vi = 0usize;
    let mut ai = 0usize;
    let priming = header.priming as usize;
    let mut decoded_samples: usize = 0;
    let end_us = recs
        .iter()
        .map(|r| r.pts_us.saturating_add(r.dur_us))
        .max()
        .unwrap_or(0);
    let start = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        let elapsed_us = start.elapsed().as_micros() as u64;
        position.store((elapsed_us / 1000).min(duration_ms), Ordering::Relaxed);
        if elapsed_us >= end_us + 120_000 {
            break;
        }

        // 视频：按 pts 提交并按实时解码出帧
        if let Some(dec) = video_dec.as_mut() {
            while vi < vrecs.len() {
                let r = vrecs[vi];
                if r.pts_us > elapsed_us + 10_000 {
                    break;
                }
                match dec.submit(EncodedInput::new(
                    VideoCodec::H264,
                    r.data.clone(),
                    r.keyframe,
                    r.pts_us,
                )) {
                    Ok(()) => vi += 1,
                    Err(DecodeError::Busy) => break,
                    Err(DecodeError::NeedKeyframe) => {
                        vi += 1;
                    }
                    Err(e) => return Err(format!("H.264 解码错误：{e}")),
                }
            }
            while let Some(res) = dec.poll() {
                if let Ok(vf) = res {
                    if let Ok(rgba) = codec::video_frame_to_rgba(&vf) {
                        if let Ok(mut g) = frame.lock() {
                            *g = Some(rgba);
                        }
                    }
                }
            }
        }

        // 音频：按 pts 解码 AAC 并推入环形缓冲
        while ai < arecs.len() {
            let r = arecs[ai];
            if r.pts_us > elapsed_us {
                break;
            }
            let pcm = codec::aac_decode_frame(&mut audio_dec, &r.data)?;
            let mut samples: &[f32] = &pcm;
            if decoded_samples < priming {
                let skip = (priming - decoded_samples).min(samples.len());
                decoded_samples += skip;
                samples = &samples[skip..];
            }
            if !samples.is_empty() {
                decoded_samples += samples.len();
                if let Ok(mut q) = ring.lock() {
                    if q.len() < 48_000 * 4 {
                        q.extend(samples.iter().copied());
                    }
                }
            }
            ai += 1;
        }

        thread::sleep(Duration::from_millis(2));
    }

    position.store(duration_ms, Ordering::Relaxed);
    Ok(())
}
