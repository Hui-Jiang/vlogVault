use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::crypto::cipher::{ChunkedWriter, DEFAULT_CHUNK_SIZE};
use crate::media::audio::{start_mic_capture, AudioCapture};
use crate::media::codec::{self, AAC_FRAME_SAMPLES, AUDIO_SAMPLE_RATE, VIDEO_FPS};
use crate::media::container::{ContainerHeader, Rec};
use crate::media::overlay::{OverlayConfig, OverlayRenderer, RgbaFrame};

/// 录制结果（加密完成后返回，由上层写入 vault 索引）。
#[derive(Debug, Clone)]
pub struct RecordingResult {
    pub item_id: u32,
    pub has_video: bool,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// 加密文件的大小（字节）
    pub size_bytes: u64,
}

/// 预览 + 录制会话：持有摄像头帧源、麦克风采集与编码线程。
pub struct PreviewSession {
    pub project_name: String,
    pub overlay_cfg: Arc<Mutex<OverlayConfig>>,
    pub preview: Arc<Mutex<Option<RgbaFrame>>>,
    pub dims: Arc<Mutex<(u32, u32)>>,
    pub camera_ok: bool,
    pub camera_error: Option<String>,
    pub audio_ok: bool,
    pub audio_error: Option<String>,
    audio: Option<AudioCapture>,
    audio_level: Arc<std::sync::atomic::AtomicU32>,
    stop: Arc<AtomicBool>,
    camera_join: Option<JoinHandle<()>>,
    router_join: Option<JoinHandle<()>>,
    rec_video_tx: Arc<Mutex<Option<SyncSender<RgbaFrame>>>>,
    rec_audio_tx: Arc<Mutex<Option<SyncSender<Vec<f32>>>>>,
    backend: Option<Arc<dyn kessel_video::VideoBackend>>,
    recording: Option<ActiveRecording>,
}

struct ActiveRecording {
    item_id: u32,
    writer: Arc<Mutex<ChunkedWriter<fs::File>>>,
    vjoin: Option<JoinHandle<Result<(), String>>>,
    ajoin: JoinHandle<Result<(), String>>,
    tmp_path: PathBuf,
    final_path: PathBuf,
    started: Instant,
    has_video: bool,
    width: u32,
    height: u32,
}

impl PreviewSession {
    pub fn start(project_name: String, overlay_cfg: OverlayConfig) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let preview: Arc<Mutex<Option<RgbaFrame>>> = Arc::new(Mutex::new(None));
        let dims = Arc::new(Mutex::new((0u32, 0u32)));
        let overlay_cfg = Arc::new(Mutex::new(overlay_cfg));
        let rec_video_tx: Arc<Mutex<Option<SyncSender<RgbaFrame>>>> = Arc::new(Mutex::new(None));
        let rec_audio_tx: Arc<Mutex<Option<SyncSender<Vec<f32>>>>> = Arc::new(Mutex::new(None));

        // 媒体后端（Media Foundation）
        let backend = match codec::create_backend() {
            Ok(b) => Some(b),
            Err(_) => None,
        };

        // 摄像头
        let mut camera_ok = false;
        let mut camera_error = None;
        let mut camera_join = None;
        if let Some(b) = &backend {
            match codec::open_camera(b) {
                Ok(mut source) => {
                    camera_ok = true;
                    let renderer = OverlayRenderer::load_system_font().map(Arc::new);
                    let stop_c = stop.clone();
                    let preview_c = preview.clone();
                    let dims_c = dims.clone();
                    let cfg_c = overlay_cfg.clone();
                    let tx_c = rec_video_tx.clone();
                    let project_c = project_name.clone();
                    camera_join = Some(thread::spawn(move || {
                        while !stop_c.load(Ordering::Relaxed) {
                            if let Some(frame) = source.try_recv() {
                                let mut rgba = match codec::video_frame_to_rgba(&frame) {
                                    Ok(f) => f,
                                    Err(_) => continue,
                                };
                                let cfg = cfg_c.lock().map(|g| g.clone()).unwrap_or_default();
                                if let Some(r) = &renderer {
                                    r.compose(&mut rgba, &cfg, &project_c, chrono::Local::now());
                                }
                                if let Ok(mut d) = dims_c.lock() {
                                    *d = (rgba.width, rgba.height);
                                }
                                if let Some(tx) = tx_c.lock().ok().and_then(|g| g.clone()) {
                                    let _ = tx.try_send(rgba.clone());
                                }
                                if let Ok(mut p) = preview_c.lock() {
                                    *p = Some(rgba);
                                }
                            } else {
                                thread::sleep(Duration::from_millis(4));
                            }
                        }
                    }));
                }
                Err(e) => camera_error = Some(e),
            }
        } else {
            camera_error = Some("无法初始化系统媒体后端（Media Foundation）".to_string());
        }

        // 麦克风采集 -> 路由线程 -> 当前录制会话
        let (pcm_tx, pcm_rx) = sync_channel::<Vec<f32>>(128);
        let sink: Arc<dyn Fn(&[f32]) + Send + Sync> = Arc::new(move |samples: &[f32]| {
            let _ = pcm_tx.try_send(samples.to_vec());
        });
        let (audio, audio_ok, audio_error, audio_level) = match start_mic_capture(sink) {
            Ok(cap) => {
                let lvl = cap.level.clone();
                (Some(cap), true, None, lvl)
            }
            Err(e) => (
                None,
                false,
                Some(e),
                Arc::new(std::sync::atomic::AtomicU32::new(0)),
            ),
        };

        let router_join = if audio_ok {
            let stop_r = stop.clone();
            let tx_r = rec_audio_tx.clone();
            let level_r = audio_level.clone();
            Some(thread::spawn(move || {
                let mut pending: Vec<f32> = Vec::with_capacity(4096);
                while !stop_r.load(Ordering::Relaxed) {
                    match pcm_rx.recv_timeout(Duration::from_millis(40)) {
                        Ok(chunk) => pending.extend_from_slice(&chunk),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    let active = tx_r.lock().ok().and_then(|g| g.clone());
                    match active {
                        Some(tx) => {
                            while pending.len() >= AAC_FRAME_SAMPLES {
                                let block: Vec<f32> = pending.drain(..AAC_FRAME_SAMPLES).collect();
                                let _ = tx.try_send(block);
                            }
                        }
                        None => {
                            pending.clear();
                            level_r.store(0f32.to_bits(), Ordering::Relaxed);
                        }
                    }
                }
            }))
        } else {
            None
        };

        Self {
            project_name,
            overlay_cfg,
            preview,
            dims,
            camera_ok,
            camera_error,
            audio_ok,
            audio_error,
            audio,
            audio_level,
            stop,
            camera_join,
            router_join,
            rec_video_tx,
            rec_audio_tx,
            backend,
            recording: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn recording_elapsed_ms(&self) -> Option<u64> {
        self.recording
            .as_ref()
            .map(|r| r.started.elapsed().as_millis() as u64)
    }

    pub fn audio_level(&self) -> f32 {
        if let Some(cap) = &self.audio {
            cap.level()
        } else {
            f32::from_bits(self.audio_level.load(Ordering::Relaxed))
        }
    }

    pub fn video_dims(&self) -> (u32, u32) {
        self.dims.lock().map(|d| *d).unwrap_or((0, 0))
    }

    /// 开始录制：开临时 `.enc.tmp`，边编码边分块加密写入。
    pub fn start_recording(
        &mut self,
        vault_dir: &Path,
        key: &[u8; 32],
        item_id: u32,
    ) -> Result<(), String> {
        if self.recording.is_some() {
            return Err("正在录制中".to_string());
        }
        if !self.audio_ok {
            return Err(format!(
                "未检测到可用麦克风，无法录制：{}",
                self.audio_error.as_deref().unwrap_or("")
            ));
        }
        let (w, h) = self.video_dims();
        let has_video = self.camera_ok && w > 0 && h > 0;

        let (aac_enc, asc, priming) = codec::new_aac_encoder()?;
        let header = ContainerHeader {
            width: if has_video { w } else { 0 },
            height: if has_video { h } else { 0 },
            fps: if has_video { VIDEO_FPS } else { 0 },
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: 1,
            aac_asc: asc,
            priming,
        };

        let tmp_path = vault_dir.join(format!("{:08}.enc.tmp", item_id));
        let final_path = vault_dir.join(format!("{:08}.enc", item_id));
        let file = fs::File::create(&tmp_path).map_err(|e| format!("无法创建录制文件：{e}"))?;
        let mut writer =
            ChunkedWriter::new(file, key, DEFAULT_CHUNK_SIZE).map_err(|e| e.to_string())?;
        writer
            .write_all(&header.to_bytes())
            .map_err(|e| e.to_string())?;
        let writer = Arc::new(Mutex::new(writer));

        let started = Instant::now();

        // 视频编码线程（仅在摄像头可用时）
        let mut vjoin = None;
        if has_video {
            let (vtx, vrx) = sync_channel::<RgbaFrame>(8);
            if let Ok(mut g) = self.rec_video_tx.lock() {
                *g = Some(vtx);
            }
            let backend = self.backend.clone().ok_or("媒体后端不可用")?;
            let writer_v = writer.clone();
            vjoin = Some(thread::spawn(move || {
                run_video_encoder(backend, w, h, writer_v, vrx, started)
            }));
        }

        // 音频编码线程
        let (atx, arx) = sync_channel::<Vec<f32>>(64);
        if let Ok(mut g) = self.rec_audio_tx.lock() {
            *g = Some(atx);
        }
        let writer_a = writer.clone();
        let ajoin = thread::spawn(move || run_audio_encoder(writer_a, arx, aac_enc));

        self.recording = Some(ActiveRecording {
            item_id,
            writer,
            vjoin,
            ajoin,
            tmp_path,
            final_path,
            started,
            has_video,
            width: if has_video { w } else { 0 },
            height: if has_video { h } else { 0 },
        });
        Ok(())
    }

    /// 停止录制：冲刷编码器、完成加密文件头、改名 `.enc`，返回录制结果。
    pub fn stop_recording(&mut self) -> Result<RecordingResult, String> {
        let mut rec = self.recording.take().ok_or("当前没有正在进行的录制")?;
        if let Ok(mut g) = self.rec_video_tx.lock() {
            g.take();
        }
        if let Ok(mut g) = self.rec_audio_tx.lock() {
            g.take();
        }
        if let Some(j) = rec.vjoin.take() {
            j.join()
                .map_err(|_| "视频编码线程异常退出".to_string())??;
        }
        rec.ajoin
            .join()
            .map_err(|_| "音频编码线程异常退出".to_string())??;

        let writer_mutex = Arc::try_unwrap(rec.writer)
            .map_err(|_| "加密写入器仍被占用".to_string())?;
        let writer = writer_mutex
            .into_inner()
            .map_err(|_| "加密写入器状态异常".to_string())?;
        writer.finish().map_err(|e| format!("完成加密文件失败：{e}"))?;

        if rec.final_path.exists() {
            let _ = fs::remove_file(&rec.final_path);
        }
        fs::rename(&rec.tmp_path, &rec.final_path).map_err(|e| format!("保存录制文件失败：{e}"))?;
        let size_bytes = fs::metadata(&rec.final_path)
            .map(|m| m.len())
            .unwrap_or(0);
        let duration_ms = rec.started.elapsed().as_millis() as u64;
        Ok(RecordingResult {
            item_id: rec.item_id,
            has_video: rec.has_video,
            width: rec.width,
            height: rec.height,
            duration_ms,
            size_bytes,
        })
    }
}

impl Drop for PreviewSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // 正在录制时尽量安全收尾
        if self.recording.is_some() {
            let _ = self.stop_recording();
        }
        if let Some(j) = self.camera_join.take() {
            let _ = j.join();
        }
        if let Some(j) = self.router_join.take() {
            let _ = j.join();
        }
        self.audio.take();
    }
}

fn write_rec(writer: &Arc<Mutex<ChunkedWriter<fs::File>>>, rec: &Rec) -> Result<(), String> {
    let bytes = rec.to_bytes();
    writer
        .lock()
        .map_err(|_| "加密写入器锁异常".to_string())?
        .write_all(&bytes)
        .map_err(|e| format!("写入加密文件失败：{e}"))
}

fn run_video_encoder(
    backend: Arc<dyn kessel_video::VideoBackend>,
    width: u32,
    height: u32,
    writer: Arc<Mutex<ChunkedWriter<fs::File>>>,
    rx: Receiver<RgbaFrame>,
    started: Instant,
) -> Result<(), String> {
    let mut encoder = codec::new_h264_encoder(&backend, width, height, 3_000_000)?;
    let frame_dur_us = 1_000_000 / VIDEO_FPS as u64;
    while let Ok(frame) = rx.recv() {
        let pts_us = started.elapsed().as_micros() as u64;
        let vf = codec::rgba_to_video_frame(&frame, pts_us)?;
        codec::submit_video(&mut encoder, &vf)?;
        drain_video_encoder(&mut encoder, &writer, frame_dur_us)?;
    }
    // 收尾：等待编码器吐出剩余帧
    let deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < deadline {
        drain_video_encoder(&mut encoder, &writer, frame_dur_us)?;
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

fn drain_video_encoder(
    encoder: &mut Box<dyn kessel_video::VideoEncoder>,
    writer: &Arc<Mutex<ChunkedWriter<fs::File>>>,
    frame_dur_us: u64,
) -> Result<(), String> {
    while let Some(res) = encoder.poll() {
        let ef = res.map_err(|e| format!("H.264 编码错误：{e}"))?;
        let rec = Rec::video(ef.data.to_vec(), ef.keyframe, ef.capture_us, frame_dur_us);
        write_rec(writer, &rec)?;
    }
    Ok(())
}

fn run_audio_encoder(
    writer: Arc<Mutex<ChunkedWriter<fs::File>>>,
    rx: Receiver<Vec<f32>>,
    mut encoder: ruaac::AacEncoder,
) -> Result<(), String> {
    let mut pending: Vec<f32> = Vec::with_capacity(AAC_FRAME_SAMPLES * 2);
    let mut au = Vec::new();
    let mut au_index: u64 = 0;
    let frame_dur_us = AAC_FRAME_SAMPLES as u64 * 1_000_000 / AUDIO_SAMPLE_RATE as u64;
    let mut encode_block = |block: &[f32], au_index: &mut u64| -> Result<(), String> {
        if codec::aac_encode_frame(&mut encoder, block, &mut au)? {
            let pts_us = *au_index * frame_dur_us;
            let rec = Rec::audio(std::mem::take(&mut au), pts_us, frame_dur_us);
            write_rec(&writer, &rec)?;
            *au_index += 1;
        }
        Ok(())
    };
    while let Ok(chunk) = rx.recv() {
        pending.extend_from_slice(&chunk);
        while pending.len() >= AAC_FRAME_SAMPLES {
            let block: Vec<f32> = pending.drain(..AAC_FRAME_SAMPLES).collect();
            encode_block(&block, &mut au_index)?;
        }
    }
    if !pending.is_empty() {
        pending.resize(AAC_FRAME_SAMPLES, 0.0);
        encode_block(&pending, &mut au_index)?;
    }
    while encoder.finish(&mut au).map_err(|e| format!("AAC 收尾失败：{e}"))? {
        let pts_us = au_index * frame_dur_us;
        let rec = Rec::audio(std::mem::take(&mut au), pts_us, frame_dur_us);
        write_rec(&writer, &rec)?;
        au_index += 1;
    }
    Ok(())
}
