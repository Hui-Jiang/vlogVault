use std::io::{Seek, SeekFrom, Write};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use rand::RngCore;

/// 文件魔数。
pub const MAGIC: &[u8; 4] = b"VLT1";
pub const FORMAT_VERSION: u16 = 1;
/// 默认分块大小 1 MiB，便于内存播放按块解密与滑动窗口。
pub const DEFAULT_CHUNK_SIZE: u32 = 1024 * 1024;
const MIN_CHUNK_SIZE: u32 = 1024;
const MAX_CHUNK_SIZE: u32 = 64 * 1024 * 1024;
pub const HEADER_LEN: usize = 24;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const PREFIX_LEN: usize = 12;
const CT_OFFSET: usize = 4 + NONCE_LEN;
const RECORD_OVERHEAD: usize = CT_OFFSET + TAG_LEN;

#[derive(Debug, thiserror::Error)]
pub enum CipherError {
    #[error("密文格式无效")]
    InvalidFormat,
    #[error("密文认证失败（口令错误或数据被篡改）")]
    AuthFailed,
    #[error("分块索引越界")]
    BadChunk,
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkedHeader {
    pub chunk_size: u32,
    pub plain_len: u64,
    pub chunk_count: u32,
}

impl ChunkedHeader {
    fn prefix(&self) -> [u8; PREFIX_LEN] {
        let mut p = [0u8; PREFIX_LEN];
        p[0..4].copy_from_slice(MAGIC);
        p[4..6].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        p[6..8].copy_from_slice(&0u16.to_le_bytes());
        p[8..12].copy_from_slice(&self.chunk_size.to_le_bytes());
        p
    }

    fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[0..12].copy_from_slice(&self.prefix());
        h[12..20].copy_from_slice(&self.plain_len.to_le_bytes());
        h[20..24].copy_from_slice(&self.chunk_count.to_le_bytes());
        h
    }

    fn parse(bytes: &[u8]) -> Result<Self, CipherError> {
        if bytes.len() < HEADER_LEN {
            return Err(CipherError::InvalidFormat);
        }
        if &bytes[0..4] != MAGIC {
            return Err(CipherError::InvalidFormat);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != FORMAT_VERSION {
            return Err(CipherError::InvalidFormat);
        }
        let chunk_size = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(CipherError::InvalidFormat);
        }
        let mut pl = [0u8; 8];
        pl.copy_from_slice(&bytes[12..20]);
        let plain_len = u64::from_le_bytes(pl);
        let chunk_count = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        let expected = if plain_len == 0 {
            0
        } else {
            plain_len.div_ceil(chunk_size as u64)
        };
        if expected != chunk_count as u64 {
            return Err(CipherError::InvalidFormat);
        }
        Ok(Self {
            chunk_size,
            plain_len,
            chunk_count,
        })
    }
}

fn build_aad(prefix: &[u8; PREFIX_LEN], chunk_index: u32, plain_len: u32) -> [u8; 20] {
    let mut aad = [0u8; 20];
    aad[0..12].copy_from_slice(prefix);
    aad[12..16].copy_from_slice(&chunk_index.to_le_bytes());
    aad[16..20].copy_from_slice(&plain_len.to_le_bytes());
    aad
}

fn seal_chunk(
    cipher: &Aes256Gcm,
    prefix: &[u8; PREFIX_LEN],
    chunk_index: u32,
    plain: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if plain.len() > MAX_CHUNK_SIZE as usize {
        return Err(CipherError::InvalidFormat);
    }
    let mut nonce = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let aad = build_aad(prefix, chunk_index, plain.len() as u32);
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: &aad,
            },
        )
        .map_err(|_| CipherError::AuthFailed)?;
    let mut record = Vec::with_capacity(RECORD_OVERHEAD + plain.len());
    record.extend_from_slice(&(plain.len() as u32).to_le_bytes());
    record.extend_from_slice(&nonce);
    record.extend_from_slice(&ct);
    Ok(record)
}

fn open_chunk(
    cipher: &Aes256Gcm,
    prefix: &[u8; PREFIX_LEN],
    chunk_index: u32,
    plain_len: u32,
    nonce: &[u8],
    ct: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if nonce.len() != NONCE_LEN || ct.len() != plain_len as usize + TAG_LEN {
        return Err(CipherError::InvalidFormat);
    }
    let aad = build_aad(prefix, chunk_index, plain_len);
    cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
        .map_err(|_| CipherError::AuthFailed)
}

/// 解析出所有分块记录在密文中的 (记录起始偏移, 明文长度)，用于按块解密。
fn scan_records(header: &ChunkedHeader, enc: &[u8]) -> Result<Vec<(usize, u32)>, CipherError> {
    let mut records = Vec::with_capacity(header.chunk_count as usize);
    let mut off = HEADER_LEN;
    for i in 0..header.chunk_count {
        if off + RECORD_OVERHEAD > enc.len() {
            return Err(CipherError::InvalidFormat);
        }
        let plen = u32::from_le_bytes([enc[off], enc[off + 1], enc[off + 2], enc[off + 3]]);
        let expected_max = if i + 1 == header.chunk_count {
            (header.plain_len - header.chunk_size as u64 * (header.chunk_count as u64 - 1)) as u32
        } else {
            header.chunk_size
        };
        if plen > expected_max || (i + 1 < header.chunk_count && plen != header.chunk_size) {
            return Err(CipherError::InvalidFormat);
        }
        let record_len = RECORD_OVERHEAD + plen as usize;
        if off + record_len > enc.len() {
            return Err(CipherError::InvalidFormat);
        }
        records.push((off, plen));
        off += record_len;
    }
    if off != enc.len() {
        return Err(CipherError::InvalidFormat);
    }
    Ok(records)
}

/// 整体加密一段明文（索引等小文件）。
pub fn encrypt_bytes(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, CipherError> {
    encrypt_with_chunk_size(key, plain, DEFAULT_CHUNK_SIZE)
}

pub fn encrypt_with_chunk_size(
    key: &[u8; 32],
    plain: &[u8],
    chunk_size: u32,
) -> Result<Vec<u8>, CipherError> {
    if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
        return Err(CipherError::InvalidFormat);
    }
    let plain_len = plain.len() as u64;
    let chunk_count = if plain_len == 0 {
        0
    } else {
        plain_len.div_ceil(chunk_size as u64) as u32
    };
    let header = ChunkedHeader {
        chunk_size,
        plain_len,
        chunk_count,
    };
    let prefix = header.prefix();
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let mut out = Vec::with_capacity(
        HEADER_LEN + plain.len() + chunk_count as usize * RECORD_OVERHEAD,
    );
    out.extend_from_slice(&header.to_bytes());
    for (idx, chunk) in plain.chunks(chunk_size as usize).enumerate() {
        out.extend_from_slice(&seal_chunk(&cipher, &prefix, idx as u32, chunk)?);
    }
    Ok(out)
}

/// 整体解密（校验整个文件完整性与总长度）。
pub fn decrypt_bytes(key: &[u8; 32], enc: &[u8]) -> Result<Vec<u8>, CipherError> {
    let header = ChunkedHeader::parse(enc)?;
    let records = scan_records(&header, enc)?;
    let prefix = header.prefix();
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let mut out = Vec::with_capacity(header.plain_len as usize);
    for (idx, (off, plen)) in records.iter().enumerate() {
        let nonce = &enc[off + 4..off + 4 + NONCE_LEN];
        let ct = &enc[off + CT_OFFSET..off + CT_OFFSET + *plen as usize + TAG_LEN];
        out.extend_from_slice(&open_chunk(&cipher, &prefix, idx as u32, *plen, nonce, ct)?);
    }
    if out.len() as u64 != header.plain_len {
        return Err(CipherError::InvalidFormat);
    }
    Ok(out)
}

/// 只解密第 `chunk_index` 块，用于内存播放 / 进度拖动时按需解密。
pub fn decrypt_chunk(
    key: &[u8; 32],
    enc: &[u8],
    chunk_index: usize,
) -> Result<Vec<u8>, CipherError> {
    let header = ChunkedHeader::parse(enc)?;
    let records = scan_records(&header, enc)?;
    let (off, plen) = *records.get(chunk_index).ok_or(CipherError::BadChunk)?;
    let prefix = header.prefix();
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce = &enc[off + 4..off + 4 + NONCE_LEN];
    let ct = &enc[off + CT_OFFSET..off + CT_OFFSET + plen as usize + TAG_LEN];
    open_chunk(&cipher, &prefix, chunk_index as u32, plen, nonce, ct)
}

pub fn read_header(enc: &[u8]) -> Result<ChunkedHeader, CipherError> {
    ChunkedHeader::parse(enc)
}

/// 流式分块加密写入器：录制时边编码边加密直接写入 `.enc`，明文不落盘。
pub struct ChunkedWriter<W: Write + Seek> {
    inner: W,
    cipher: Aes256Gcm,
    prefix: [u8; PREFIX_LEN],
    chunk_size: usize,
    buf: Vec<u8>,
    chunk_index: u32,
    total_plain: u64,
    finished: bool,
}

impl<W: Write + Seek> ChunkedWriter<W> {
    pub fn new(mut inner: W, key: &[u8; 32], chunk_size: u32) -> Result<Self, CipherError> {
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(CipherError::InvalidFormat);
        }
        let placeholder = ChunkedHeader {
            chunk_size,
            plain_len: 0,
            chunk_count: 0,
        };
        let prefix = placeholder.prefix();
        inner.write_all(&[0u8; HEADER_LEN])?;
        Ok(Self {
            inner,
            cipher: Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key)),
            prefix,
            chunk_size: chunk_size as usize,
            buf: Vec::with_capacity(chunk_size as usize),
            chunk_index: 0,
            total_plain: 0,
            finished: false,
        })
    }

    pub fn write_all(&mut self, mut data: &[u8]) -> Result<(), CipherError> {
        while !data.is_empty() {
            let space = self.chunk_size - self.buf.len();
            let take = space.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == self.chunk_size {
                self.flush_chunk()?;
            }
        }
        Ok(())
    }

    fn flush_chunk(&mut self) -> Result<(), CipherError> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let record = seal_chunk(&self.cipher, &self.prefix, self.chunk_index, &self.buf)?;
        self.inner.write_all(&record)?;
        self.total_plain += self.buf.len() as u64;
        self.chunk_index += 1;
        self.buf.clear();
        Ok(())
    }

    /// 结束写入：冲刷最后一块并回填文件头，返回明文总长度。
    pub fn finish(mut self) -> Result<u64, CipherError> {
        self.flush_chunk()?;
        let header = ChunkedHeader {
            chunk_size: self.chunk_size as u32,
            plain_len: self.total_plain,
            chunk_count: self.chunk_index,
        };
        self.inner.flush()?;
        self.inner.seek(SeekFrom::Start(0))?;
        self.inner.write_all(&header.to_bytes())?;
        self.inner.flush()?;
        self.finished = true;
        Ok(self.total_plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn key() -> [u8; 32] {
        [42u8; 32]
    }

    #[test]
    fn roundtrip_multiple_chunks() {
        let plain: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let enc = encrypt_with_chunk_size(&key(), &plain, 1024).unwrap();
        let header = read_header(&enc).unwrap();
        assert_eq!(header.chunk_count, 10);
        assert_eq!(header.plain_len, 10_000);
        let dec = decrypt_bytes(&key(), &enc).unwrap();
        assert_eq!(dec, plain);
    }

    #[test]
    fn roundtrip_empty() {
        let enc = encrypt_bytes(&key(), b"").unwrap();
        assert_eq!(decrypt_bytes(&key(), &enc).unwrap(), b"");
    }

    #[test]
    fn wrong_key_fails() {
        let enc = encrypt_bytes(&key(), b"secret payload").unwrap();
        let mut bad = key();
        bad[0] ^= 0xff;
        assert!(matches!(
            decrypt_bytes(&bad, &enc),
            Err(CipherError::AuthFailed)
        ));
    }

    #[test]
    fn tamper_is_detected() {
        let mut enc = encrypt_with_chunk_size(&key(), b"0123456789abcdef", 1024).unwrap();
        let last = enc.len() - 1;
        enc[last] ^= 0x01;
        assert!(matches!(
            decrypt_bytes(&key(), &enc),
            Err(CipherError::AuthFailed)
        ));
    }

    #[test]
    fn chunk_random_access_matches_full() {
        let plain: Vec<u8> = (0..5000u32).map(|i| (i % 199) as u8).collect();
        let enc = encrypt_with_chunk_size(&key(), &plain, 1024).unwrap();
        for idx in 0..5 {
            let got = decrypt_chunk(&key(), &enc, idx).unwrap();
            assert_eq!(got, &plain[idx * 1024..(idx * 1024 + 1024).min(plain.len())]);
        }
        assert!(matches!(
            decrypt_chunk(&key(), &enc, 5),
            Err(CipherError::BadChunk)
        ));
    }

    #[test]
    fn chunk_reorder_is_detected() {
        // 交换前两块：应在解密第一块时认证失败。
        let plain: Vec<u8> = (0..2048u32).map(|i| (i % 251) as u8).collect();
        let enc = encrypt_with_chunk_size(&key(), &plain, 1024).unwrap();
        let mut rec1 = Vec::new();
        let mut off = HEADER_LEN;
        for _ in 0..2 {
            let plen = u32::from_le_bytes([enc[off], enc[off + 1], enc[off + 2], enc[off + 3]]);
            let end = off + RECORD_OVERHEAD + plen as usize;
            rec1.push(enc[off..end].to_vec());
            off = end;
        }
        let mut swapped = Vec::new();
        swapped.extend_from_slice(&enc[..HEADER_LEN]);
        swapped.extend_from_slice(&rec1[1]);
        swapped.extend_from_slice(&rec1[0]);
        assert!(matches!(
            decrypt_bytes(&key(), &swapped),
            Err(CipherError::AuthFailed)
        ));
    }

    #[test]
    fn streaming_writer_matches_reader() {
        let plain: Vec<u8> = (0..7777u32).map(|i| (i % 253) as u8).collect();
        let mut cursor = Cursor::new(Vec::new());
        let mut w = ChunkedWriter::new(&mut cursor, &key(), 1024).unwrap();
        w.write_all(&plain[..100]).unwrap();
        w.write_all(&plain[100..3000]).unwrap();
        w.write_all(&plain[3000..]).unwrap();
        let total = w.finish().unwrap();
        assert_eq!(total, plain.len() as u64);
        let enc = cursor.into_inner();
        let header = read_header(&enc).unwrap();
        assert_eq!(header.plain_len, plain.len() as u64);
        assert_eq!(decrypt_bytes(&key(), &enc).unwrap(), plain);
    }
}
