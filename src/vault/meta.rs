use serde::{Deserialize, Serialize};

use crate::crypto::passphrase::SCHEME;
use crate::crypto::KdfParams;

pub const META_VERSION: u16 = 1;
pub const META_FILE: &str = "vault.meta";
pub const INDEX_FILE: &str = "index.enc";

/// `vault.meta` 为明文元数据，不含任何隐私内容与密钥材料。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultMeta {
    pub version: u16,
    pub kdf: KdfParams,
    /// 每个保险箱随机 32 字节 salt。
    pub salt: Vec<u8>,
    /// 口令拼接规则版本。
    pub passphrase_scheme: String,
}

impl VaultMeta {
    pub fn new(salt: Vec<u8>) -> Self {
        Self {
            version: META_VERSION,
            kdf: KdfParams::default_argon2id(),
            salt,
            passphrase_scheme: SCHEME.to_string(),
        }
    }

    pub fn with_kdf(salt: Vec<u8>, kdf: KdfParams) -> Self {
        Self {
            version: META_VERSION,
            kdf,
            salt,
            passphrase_scheme: SCHEME.to_string(),
        }
    }
}
