use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    pub algo: String,
    pub mem_kib: u32,
    pub iters: u32,
    pub parallelism: u32,
}

impl KdfParams {
    /// 桌面端默认参数：64 MiB 内存、3 轮、4 并行。
    pub fn default_argon2id() -> Self {
        Self {
            algo: "argon2id".to_string(),
            mem_kib: 64 * 1024,
            iters: 3,
            parallelism: 4,
        }
    }

    #[cfg(test)]
    pub fn test_fast() -> Self {
        Self {
            algo: "argon2id".to_string(),
            mem_kib: 8 * 1024,
            iters: 1,
            parallelism: 1,
        }
    }

    pub fn validate(&self) -> Result<(), KdfError> {
        if self.algo != "argon2id" {
            return Err(KdfError::InvalidParams);
        }
        if !(8 * 1024..=1024 * 1024).contains(&self.mem_kib) {
            return Err(KdfError::InvalidParams);
        }
        if !(1..=16).contains(&self.iters) {
            return Err(KdfError::InvalidParams);
        }
        if !(1..=16).contains(&self.parallelism) {
            return Err(KdfError::InvalidParams);
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KdfError {
    #[error("Argon2id 参数无效")]
    InvalidParams,
    #[error("salt 长度不足")]
    SaltTooShort,
    #[error("Argon2id 派生失败: {0}")]
    Argon2(String),
}

/// 32 字节主密钥。只在内存中存在，Drop 时清零。
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct MasterKey([u8; 32]);

impl MasterKey {
    pub fn derive(passphrase: &str, salt: &[u8], params: &KdfParams) -> Result<Self, KdfError> {
        params.validate()?;
        if salt.len() < 16 {
            return Err(KdfError::SaltTooShort);
        }
        let argon_params = Params::new(
            params.mem_kib,
            params.iters,
            params.parallelism,
            Some(32),
        )
        .map_err(|_| KdfError::InvalidParams)?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
        let mut key = [0u8; 32];
        argon2
            .hash_password_into(passphrase.as_bytes(), salt, &mut key)
            .map_err(|e| KdfError::Argon2(e.to_string()))?;
        Ok(Self(key))
    }

    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    fn subkey(&self, info: &str) -> [u8; 32] {
        let hk = Hkdf::<Sha256>::new(None, &self.0);
        let mut okm = [0u8; 32];
        hk.expand(info.as_bytes(), &mut okm)
            .expect("32 字节 HKDF 输出不会失败");
        okm
    }

    pub fn index_key(&self) -> [u8; 32] {
        self.subkey("vlogvault:index:v1")
    }

    pub fn file_key(&self, file_id: u32) -> [u8; 32] {
        self.subkey(&format!("vlogvault:file:v1:{file_id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_is_deterministic_and_salt_dependent() {
        let salt = [7u8; 16];
        let p = KdfParams::test_fast();
        let k1 = MasterKey::derive("a b c d e f g h i", &salt, &p).unwrap();
        let k2 = MasterKey::derive("a b c d e f g h i", &salt, &p).unwrap();
        assert_eq!(k1.expose(), k2.expose());

        let mut salt2 = salt;
        salt2[0] ^= 1;
        let k3 = MasterKey::derive("a b c d e f g h i", &salt2, &p).unwrap();
        assert_ne!(k1.expose(), k3.expose());

        let k4 = MasterKey::derive("a b c d e f g h j", &salt, &p).unwrap();
        assert_ne!(k1.expose(), k4.expose());
    }

    #[test]
    fn subkeys_are_separated() {
        let salt = [1u8; 16];
        let k = MasterKey::derive("a b c d e f g h i", &salt, &KdfParams::test_fast()).unwrap();
        assert_ne!(k.index_key(), k.file_key(1));
        assert_ne!(k.file_key(1), k.file_key(2));
        assert_eq!(k.index_key(), k.index_key());
    }

    #[test]
    fn rejects_bad_params_and_short_salt() {
        let p = KdfParams::test_fast();
        assert!(matches!(
            MasterKey::derive("x", &[0u8; 8], &p),
            Err(KdfError::SaltTooShort)
        ));
        let bad = KdfParams {
            algo: "argon2id".into(),
            mem_kib: 1,
            iters: 1,
            parallelism: 1,
        };
        assert!(matches!(
            MasterKey::derive("x", &[0u8; 16], &bad),
            Err(KdfError::InvalidParams)
        ));
    }
}
