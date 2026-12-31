use std::fs::File;
use std::time::{Duration, Instant};

use vlogvault::crypto::cipher::{decrypt_bytes, ChunkedWriter, DEFAULT_CHUNK_SIZE};
use vlogvault::media::codec;
use vlogvault::media::container::{self, ContainerHeader, Rec, KIND_AUDIO, KIND_VIDEO};
use vlogvault::media::overlay::RgbaFrame;

fn wait_some<T>(mut f: impl FnMut() -> Option<T>, ms: u64) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if start.elapsed().as_millis() as u64 > ms {
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// 端到端验证：合成帧/音频 -> H.264/AAC 编码 -> 容器 -> 分块加密写文件
/// -> 读密文解密 -> 解析容器 -> H.264/AAC 解码。不需要摄像头/麦克风硬件。
#[test]
fn record_encrypt_and_decode_roundtrip() {
    let backend = codec::create_backend().expect("Media Foundation 后端可用");
    let mut henc = codec::new_h264_encoder(&backend, 160, 90, 400_000).unwrap();
    let (mut aenc, asc, priming) = codec::new_aac_encoder().unwrap();

    let header = ContainerHeader {
        width: 160,
        height: 90,
        fps: 30,
        sample_rate: 48_000,
        channels: 1,
        aac_asc: asc,
        priming,
    };

    let tmp = std::env::temp_dir().join(format!(
        "vlogvault_media_roundtrip_{}.enc",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&tmp);
    let key = [7u8; 32];
    let file = File::create(&tmp).unwrap();
    let mut writer = ChunkedWriter::new(file, &key, DEFAULT_CHUNK_SIZE).unwrap();
    writer.write_all(&header.to_bytes()).unwrap();

    // 5 帧视频
    let mut video_written = 0usize;
    for i in 0..5u64 {
        let frame = RgbaFrame::synthetic(160, 90);
        let vf = codec::rgba_to_video_frame(&frame, i * 33_333).unwrap();
        codec::submit_video(&mut henc, &vf).unwrap();
        if let Some(ef) = wait_some(|| henc.poll(), 2000) {
            let ef = ef.expect("编码不应失败");
            let rec = Rec::video(ef.data.to_vec(), ef.keyframe, ef.capture_us, 33_333);
            writer.write_all(&rec.to_bytes()).unwrap();
            video_written += 1;
        }
    }
    assert!(video_written >= 1, "应至少产出一帧 H.264");

    // 10 帧音频
    let mut audio_written = 0usize;
    let mut au = Vec::new();
    for i in 0..10u64 {
        let block = vec![0.05f32; 1024];
        if codec::aac_encode_frame(&mut aenc, &block, &mut au).unwrap() {
            let rec = Rec::audio(std::mem::take(&mut au), i * 21_333, 21_333);
            writer.write_all(&rec.to_bytes()).unwrap();
            audio_written += 1;
        }
    }
    while aenc.finish(&mut au).unwrap() {
        let rec = Rec::audio(std::mem::take(&mut au), 0, 21_333);
        writer.write_all(&rec.to_bytes()).unwrap();
        audio_written += 1;
    }
    assert!(audio_written >= 10, "应产出至少 10 帧 AAC");

    let plain_len = writer.finish().unwrap();
    let enc = std::fs::read(&tmp).unwrap();
    // 磁盘密文中不应出现容器魔数明文
    assert!(!enc.windows(4).any(|w| w == container::MAGIC));

    let plain = decrypt_bytes(&key, &enc).unwrap();
    assert_eq!(plain.len() as u64, plain_len);
    let (h, recs) = container::parse_all(&plain).unwrap();
    assert_eq!(h.width, 160);
    assert_eq!(h.height, 90);
    let vrecs: Vec<&Rec> = recs.iter().filter(|r| r.kind == KIND_VIDEO).collect();
    let arecs: Vec<&Rec> = recs.iter().filter(|r| r.kind == KIND_AUDIO).collect();
    assert_eq!(vrecs.len(), video_written);
    assert_eq!(arecs.len(), audio_written);

    // 解码一帧 H.264
    let mut hdec = codec::new_h264_decoder(&backend).unwrap();
    let first = vrecs.iter().find(|r| r.keyframe).unwrap_or(&vrecs[0]);
    hdec.submit(kessel_video::EncodedInput::new(
        kessel_video::VideoCodec::H264,
        first.data.clone(),
        first.keyframe,
        first.pts_us,
    ))
    .unwrap();
    let decoded = wait_some(|| hdec.poll(), 3000)
        .expect("解码器应有输出")
        .expect("解码不应失败");
    assert_eq!((decoded.width, decoded.height), (160, 90));
    let rgba = codec::video_frame_to_rgba(&decoded).unwrap();
    assert_eq!(rgba.data.len(), 160 * 90 * 4);

    // 解码一帧 AAC
    let mut adec = codec::new_aac_decoder(&h.aac_asc).unwrap();
    let pcm = codec::aac_decode_frame(&mut adec, &arecs[0].data).unwrap();
    assert_eq!(pcm.len(), 1024);
    assert!(pcm.iter().all(|v| v.is_finite()));

    let _ = std::fs::remove_file(&tmp);
}
