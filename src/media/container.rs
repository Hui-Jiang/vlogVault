//! 自研极简媒体容器（VREC）：H.264 Annex B 访问单元 + AAC-LC 访问单元 + 时间戳。
//! 容器字节整体作为明文交给上层分块 AES-GCM 加密，磁盘上只存 `.enc` 密文。

pub const MAGIC: &[u8; 4] = b"VREC";
pub const VERSION: u16 = 1;
pub const KIND_VIDEO: u8 = 1;
pub const KIND_AUDIO: u8 = 2;
const HEADER_FIXED_LEN: usize = 4 + 2 + 4 + 4 + 4 + 4 + 2 + 2 + 4;
const REC_FIXED_LEN: usize = 1 + 1 + 2 + 8 + 8 + 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerHeader {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub sample_rate: u32,
    pub channels: u16,
    /// AAC AudioSpecificConfig
    pub aac_asc: Vec<u8>,
    /// AAC 编码器 priming（播放时丢弃开头这些采样）
    pub priming: u32,
}

impl ContainerHeader {
    pub fn audio_only(sample_rate: u32, channels: u16, aac_asc: Vec<u8>, priming: u32) -> Self {
        Self {
            width: 0,
            height: 0,
            fps: 0,
            sample_rate,
            channels,
            aac_asc,
            priming,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_FIXED_LEN + self.aac_asc.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.fps.to_le_bytes());
        out.extend_from_slice(&self.sample_rate.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&(self.aac_asc.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.priming.to_le_bytes());
        out.extend_from_slice(&self.aac_asc);
        out
    }

    pub fn parse(bytes: &[u8]) -> Result<(Self, usize), String> {
        if bytes.len() < HEADER_FIXED_LEN {
            return Err("容器头不完整".into());
        }
        if &bytes[0..4] != MAGIC {
            return Err("容器魔数不匹配".into());
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != VERSION {
            return Err(format!("不支持的容器版本: {}", version));
        }
        let mut o = 6;
        let read_u32 = |b: &[u8], o: &mut usize| -> u32 {
            let v = u32::from_le_bytes([b[*o], b[*o + 1], b[*o + 2], b[*o + 3]]);
            *o += 4;
            v
        };
        let width = read_u32(bytes, &mut o);
        let height = read_u32(bytes, &mut o);
        let fps = read_u32(bytes, &mut o);
        let sample_rate = read_u32(bytes, &mut o);
        let channels = u16::from_le_bytes([bytes[o], bytes[o + 1]]);
        o += 2;
        let asc_len = u16::from_le_bytes([bytes[o], bytes[o + 1]]) as usize;
        o += 2;
        let priming = read_u32(bytes, &mut o);
        if o + asc_len > bytes.len() {
            return Err("AAC 配置越界".into());
        }
        let aac_asc = bytes[o..o + asc_len].to_vec();
        o += asc_len;
        if sample_rate == 0 || channels == 0 {
            return Err("音频参数无效".into());
        }
        Ok((
            Self {
                width,
                height,
                fps,
                sample_rate,
                channels,
                aac_asc,
                priming,
            },
            o,
        ))
    }

    pub fn has_video(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rec {
    pub kind: u8,
    pub keyframe: bool,
    pub pts_us: u64,
    pub dur_us: u64,
    pub data: Vec<u8>,
}

impl Rec {
    pub fn video(data: Vec<u8>, keyframe: bool, pts_us: u64, dur_us: u64) -> Self {
        Self {
            kind: KIND_VIDEO,
            keyframe,
            pts_us,
            dur_us,
            data,
        }
    }

    pub fn audio(data: Vec<u8>, pts_us: u64, dur_us: u64) -> Self {
        Self {
            kind: KIND_AUDIO,
            keyframe: false,
            pts_us,
            dur_us,
            data,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(REC_FIXED_LEN + self.data.len());
        out.push(self.kind);
        out.push(if self.keyframe { 0x01 } else { 0x00 });
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.pts_us.to_le_bytes());
        out.extend_from_slice(&self.dur_us.to_le_bytes());
        out.extend_from_slice(&(self.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.data);
        out
    }
}

/// 解析整段明文容器（回放时在内存中进行）。
pub fn parse_all(bytes: &[u8]) -> Result<(ContainerHeader, Vec<Rec>), String> {
    let (header, mut off) = ContainerHeader::parse(bytes)?;
    let mut recs = Vec::new();
    while off < bytes.len() {
        if off + REC_FIXED_LEN > bytes.len() {
            return Err("记录头越界".into());
        }
        let kind = bytes[off];
        let flags = bytes[off + 1];
        let pts_us = u64::from_le_bytes(bytes[off + 4..off + 12].try_into().unwrap());
        let dur_us = u64::from_le_bytes(bytes[off + 12..off + 20].try_into().unwrap());
        let len = u32::from_le_bytes(bytes[off + 20..off + 24].try_into().unwrap()) as usize;
        off += REC_FIXED_LEN;
        if off + len > bytes.len() {
            return Err("记录数据越界".into());
        }
        let data = bytes[off..off + len].to_vec();
        off += len;
        if kind != KIND_VIDEO && kind != KIND_AUDIO {
            return Err(format!("未知记录类型: {}", kind));
        }
        recs.push(Rec {
            kind,
            keyframe: flags & 0x01 != 0,
            pts_us,
            dur_us,
            data,
        });
    }
    Ok((header, recs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_records_roundtrip() {
        let header = ContainerHeader {
            width: 1280,
            height: 720,
            fps: 30,
            sample_rate: 48_000,
            channels: 1,
            aac_asc: vec![0x11, 0x88],
            priming: 1024,
        };
        let mut buf = header.to_bytes();
        buf.extend_from_slice(&Rec::video(vec![1, 2, 3, 4], true, 0, 33_333).to_bytes());
        buf.extend_from_slice(&Rec::audio(vec![9, 8, 7], 0, 21_333).to_bytes());
        buf.extend_from_slice(&Rec::video(vec![5, 6], false, 33_333, 33_333).to_bytes());
        let (h, recs) = parse_all(&buf).unwrap();
        assert_eq!(h, header);
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[0].kind, KIND_VIDEO);
        assert!(recs[0].keyframe);
        assert_eq!(recs[0].pts_us, 0);
        assert_eq!(recs[0].data, vec![1, 2, 3, 4]);
        assert_eq!(recs[1].kind, KIND_AUDIO);
        assert!(!recs[1].keyframe);
        assert_eq!(recs[2].data, vec![5, 6]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_all(b"not a container").is_err());
        let header = ContainerHeader::audio_only(48_000, 1, vec![0x11, 0x88], 1024);
        let mut buf = header.to_bytes();
        let mut rec = Rec::audio(vec![1, 2, 3], 0, 0).to_bytes();
        rec.truncate(rec.len() - 1);
        buf.extend_from_slice(&rec);
        assert!(parse_all(&buf).is_err());
    }
}
