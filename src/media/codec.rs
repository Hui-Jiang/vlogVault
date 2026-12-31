use std::sync::Arc;

use kessel_video::{
    no_wake, system, CaptureConstraints, DecoderConfig, EncodeOptions, EncoderConfig,
    PixelFormat, Planes, SystemConfig, VideoBackend, VideoCodec, VideoDecoder, VideoEncoder,
    VideoFrame,
};
use ruaac::{AacDecoder, AacEncoder, AudioSpecificConfig, EncoderOptions};

use crate::media::overlay::RgbaFrame;

pub const VIDEO_FPS: u32 = 30;
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AAC_FRAME_SAMPLES: usize = 1024;
pub const AAC_BITRATE_BPS: u32 = 96_000;

/// 创建系统媒体后端（Windows 上走 Media Foundation，H.264 硬件优先、系统软件编码兜底）。
pub fn create_backend() -> Result<Arc<dyn VideoBackend>, String> {
    system(SystemConfig::default()).map_err(|e| format!("无法初始化系统媒体后端: {e}"))
}

/// 请求打开默认摄像头，返回帧源。
pub fn open_camera(
    backend: &Arc<dyn VideoBackend>,
) -> Result<Box<dyn kessel_video::FrameSource>, String> {
    backend
        .open_camera(None, CaptureConstraints::new(1280, 720, VIDEO_FPS), no_wake())
        .map_err(|e| format!("无法打开摄像头: {e}"))
}

pub fn new_h264_encoder(
    backend: &Arc<dyn VideoBackend>,
    width: u32,
    height: u32,
    bitrate_bps: u32,
) -> Result<Box<dyn VideoEncoder>, String> {
    backend
        .encoder(
            EncoderConfig::h264(width, height, VIDEO_FPS, bitrate_bps),
            no_wake(),
        )
        .map_err(|e| format!("无法创建 H.264 编码器: {e}"))
}

pub fn new_h264_decoder(backend: &Arc<dyn VideoBackend>) -> Result<Box<dyn VideoDecoder>, String> {
    backend
        .decoder(DecoderConfig::new(VideoCodec::H264), no_wake())
        .map_err(|e| format!("无法创建 H.264 解码器: {e}"))
}

/// 把合成叠加层后的 RGBA 帧转成编码器可接收的 VideoFrame。
pub fn rgba_to_video_frame(frame: &RgbaFrame, capture_us: u64) -> Result<VideoFrame, String> {
    let planes = Planes::tight(
        PixelFormat::Rgba,
        frame.width,
        frame.height,
        frame.data.clone(),
    )
    .map_err(|e| format!("帧格式无效: {e}"))?;
    VideoFrame::from_planes(planes, frame.width, frame.height, capture_us)
        .map_err(|e| format!("帧构造失败: {e}"))
}

/// 解码器输出的帧转成 RGBA 帧缓冲。
pub fn video_frame_to_rgba(frame: &VideoFrame) -> Result<RgbaFrame, String> {
    let rgba = if frame.format() == PixelFormat::Rgba {
        frame.clone()
    } else {
        kessel_video::convert(frame, frame.width, frame.height, PixelFormat::Rgba)
            .map_err(|e| format!("帧转 RGBA 失败: {e}"))?
    };
    let planes = rgba.planes().ok_or_else(|| "解码帧没有 CPU 平面".to_string())?;
    Ok(RgbaFrame::from_rgba(
        rgba.width,
        rgba.height,
        planes.data.to_vec(),
    ))
}

pub fn submit_video(encoder: &mut Box<dyn VideoEncoder>, frame: &VideoFrame) -> Result<(), String> {
    match encoder.submit(frame, EncodeOptions::default()) {
        Ok(()) => Ok(()),
        Err(kessel_video::VideoError::Busy) => Ok(()), // 编码器满，跳帧
        Err(e) => Err(format!("H.264 编码失败: {e}")),
    }
}

/// 创建一个单声道 48 kHz AAC-LC 编码器，返回 (编码器, AudioSpecificConfig, priming)。
pub fn new_aac_encoder() -> Result<(AacEncoder, Vec<u8>, u32), String> {
    let options = EncoderOptions::new(AUDIO_SAMPLE_RATE, 1).bitrate(AAC_BITRATE_BPS);
    let encoder = AacEncoder::new(&options).map_err(|e| format!("无法创建 AAC 编码器: {e}"))?;
    let asc = encoder.config().to_bytes();
    let priming = encoder.priming() as u32;
    Ok((encoder, asc, priming))
}

/// 编码一帧 1024 采样的单声道 PCM；若产出访问单元则写入 `out` 并返回 true。
pub fn aac_encode_frame(
    encoder: &mut AacEncoder,
    samples: &[f32],
    out: &mut Vec<u8>,
) -> Result<bool, String> {
    debug_assert_eq!(samples.len(), AAC_FRAME_SAMPLES);
    encoder
        .encode(samples, out)
        .map_err(|e| format!("AAC 编码失败: {e}"))
}

pub fn new_aac_decoder(asc: &[u8]) -> Result<AacDecoder, String> {
    let config = AudioSpecificConfig::parse(asc).map_err(|e| format!("AAC 配置无效: {e}"))?;
    AacDecoder::new(&config).map_err(|e| format!("无法创建 AAC 解码器: {e}"))
}

/// 解码一帧 AAC 访问单元，返回单声道 PCM（1024 采样）。
pub fn aac_decode_frame(decoder: &mut AacDecoder, au: &[u8]) -> Result<Vec<f32>, String> {
    let n = decoder.channels() * decoder.frame_length();
    let mut pcm = vec![0.0f32; n];
    decoder
        .decode(au, &mut pcm)
        .map_err(|e| format!("AAC 解码失败: {e}"))?;
    if decoder.channels() >= 1 {
        Ok(pcm[..decoder.frame_length()].to_vec())
    } else {
        Err("AAC 帧没有声道".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kessel_video::EncodedInput;
    use std::time::{Duration, Instant};

    fn wait_poll<T>(mut f: impl FnMut() -> Option<T>, ms: u64) -> Option<T> {
        let start = Instant::now();
        loop {
            if let Some(v) = f() {
                return Some(v);
            }
            if start.elapsed().as_millis() as u64 > ms {
                return None;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn h264_media_foundation_roundtrip() {
        let backend = match create_backend() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("跳过：{e}");
                return;
            }
        };
        let mut encoder = match new_h264_encoder(&backend, 320, 180, 600_000) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("跳过（无 H.264 编码器）：{e}");
                return;
            }
        };
        let frame = RgbaFrame::synthetic(320, 180);
        let vf = rgba_to_video_frame(&frame, 0).unwrap();
        submit_video(&mut encoder, &vf).unwrap();
        let encoded = wait_poll(|| encoder.poll(), 3000).expect("编码器应有输出");
        let encoded = encoded.expect("编码不应报错");
        assert!(encoded.keyframe);
        assert!(!encoded.data.is_empty());

        let mut decoder = new_h264_decoder(&backend).expect("创建解码器");
        decoder
            .submit(EncodedInput::new(
                VideoCodec::H264,
                encoded.data,
                encoded.keyframe,
                encoded.capture_us,
            ))
            .expect("提交解码");
        let decoded = wait_poll(|| decoder.poll(), 3000).expect("解码器应有输出");
        let decoded = decoded.expect("解码不应报错");
        assert_eq!(decoded.width, 320);
        assert_eq!(decoded.height, 180);
        let rgba = video_frame_to_rgba(&decoded).expect("转 RGBA");
        assert_eq!(rgba.data.len(), 320 * 180 * 4);
    }

    #[test]
    fn aac_roundtrip_via_ruaac() {
        let (mut encoder, asc, _priming) = new_aac_encoder().unwrap();
        let mut aus: Vec<Vec<u8>> = Vec::new();
        let mut out = Vec::new();
        let mut phase = 0.0f32;
        for _ in 0..10 {
            let mut frame = [0.0f32; AAC_FRAME_SAMPLES];
            for s in frame.iter_mut() {
                *s = (phase).sin() * 0.2;
                phase += 2.0 * std::f32::consts::PI * 440.0 / AUDIO_SAMPLE_RATE as f32;
            }
            if aac_encode_frame(&mut encoder, &frame, &mut out).unwrap() {
                aus.push(std::mem::take(&mut out));
            }
        }
        while encoder.finish(&mut out).unwrap() {
            aus.push(std::mem::take(&mut out));
        }
        assert!(!aus.is_empty(), "应产出 AAC 访问单元");

        let mut decoder = new_aac_decoder(&asc).unwrap();
        let mut decoded_count = 0usize;
        let mut energy = 0.0f64;
        for au in &aus {
            let pcm = aac_decode_frame(&mut decoder, au).unwrap();
            decoded_count += pcm.len();
            energy += pcm.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>();
        }
        assert!(decoded_count >= 10 * AAC_FRAME_SAMPLES);
        assert!(energy > 0.0, "解码后应有音频能量");
    }
}
