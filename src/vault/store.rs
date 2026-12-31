use std::fs;
use std::path::{Path, PathBuf};

use rand::RngCore;
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::cipher::{self, CipherError};
use crate::crypto::kdf::{KdfError, KdfParams, MasterKey};
use crate::crypto::passphrase::{self, PassphraseError, SCHEME};
use crate::vault::meta::{VaultMeta, INDEX_FILE, META_FILE, META_VERSION};
use crate::vault::model::{Index, ItemId, ItemKind, MediaItem, Project, ProjectId};

pub const SALT_LEN: usize = 32;

pub fn item_file_name(id: ItemId) -> String {
    format!("{:08}.enc", id)
}

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("口令无效: {0}")]
    Passphrase(#[from] PassphraseError),
    #[error("派生密钥失败: {0}")]
    Kdf(#[from] KdfError),
    #[error("密文错误: {0}")]
    Cipher(#[from] CipherError),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("元数据损坏")]
    BadMeta,
    #[error("元数据版本不受支持: {0}")]
    UnsupportedVersion(u16),
    #[error("口令拼接规则版本不受支持: {0}")]
    UnsupportedScheme(String),
    #[error("口令错误，或保险箱数据已损坏")]
    WrongPassphrase,
    #[error("索引损坏: {0}")]
    BadIndex(String),
    #[error("项目不存在")]
    ProjectNotFound,
    #[error("条目不存在")]
    ItemNotFound,
    #[error("项目名不能为空")]
    EmptyProjectName,
    #[error("保险箱已存在：目录中已有 vault.meta")]
    AlreadyExists,
    #[error("不是有效的保险箱目录：缺少 vault.meta")]
    NotAVault,
}

fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tmp".to_string());
    let tmp = path.with_file_name(format!("{}.tmp", file_name));
    {
        use std::io::Write;
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all().ok();
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn serialize_index(index: &Index) -> Result<Vec<u8>, VaultError> {
    postcard::to_allocvec(index).map_err(|e| VaultError::BadIndex(e.to_string()))
}

/// 已解锁的保险箱。主密钥只存在于内存中，`Drop` 时清零。
pub struct Vault {
    dir: PathBuf,
    meta: VaultMeta,
    master: MasterKey,
    index_key: Zeroizing<[u8; 32]>,
    index: Index,
}

impl Vault {
    pub fn create(dir: &Path, words: &[String]) -> Result<Self, VaultError> {
        Self::create_with_kdf(dir, words, KdfParams::default_argon2id())
    }

    pub fn create_with_kdf(
        dir: &Path,
        words: &[String],
        kdf: KdfParams,
    ) -> Result<Self, VaultError> {
        let meta_path = dir.join(META_FILE);
        if meta_path.exists() {
            return Err(VaultError::AlreadyExists);
        }
        // 先校验口令格式，避免创建出半成品目录。
        let joined = passphrase::build(words)?;
        fs::create_dir_all(dir)?;

        let mut salt = vec![0u8; SALT_LEN];
        rand::rngs::OsRng.fill_bytes(&mut salt);
        let meta = VaultMeta::with_kdf(salt, kdf);

        let master = {
            let mut pw = joined;
            let result = MasterKey::derive(&pw, &meta.salt, &meta.kdf);
            pw.zeroize();
            result?
        };
        let index_key = Zeroizing::new(master.index_key());
        let index = Index::new();

        let mut plain = serialize_index(&index)?;
        let enc = cipher::encrypt_bytes(&*index_key, &plain)?;
        plain.zeroize();

        let meta_bytes = serde_json::to_vec_pretty(&meta).map_err(|_| VaultError::BadMeta)?;
        atomic_write(&meta_path, &meta_bytes)?;
        atomic_write(&dir.join(INDEX_FILE), &enc)?;

        Ok(Self {
            dir: dir.to_path_buf(),
            meta,
            master,
            index_key,
            index,
        })
    }

    pub fn open(dir: &Path, words: &[String]) -> Result<Self, VaultError> {
        let meta_path = dir.join(META_FILE);
        if !meta_path.exists() {
            return Err(VaultError::NotAVault);
        }
        let meta_bytes = fs::read(&meta_path)?;
        let meta: VaultMeta =
            serde_json::from_slice(&meta_bytes).map_err(|_| VaultError::BadMeta)?;
        if meta.version != META_VERSION {
            return Err(VaultError::UnsupportedVersion(meta.version));
        }
        if meta.passphrase_scheme != SCHEME {
            return Err(VaultError::UnsupportedScheme(meta.passphrase_scheme.clone()));
        }

        let index_enc = fs::read(dir.join(INDEX_FILE))?;

        let joined = passphrase::build(words)?;
        let master = {
            let mut pw = joined;
            let result = MasterKey::derive(&pw, &meta.salt, &meta.kdf);
            pw.zeroize();
            result?
        };
        let index_key = Zeroizing::new(master.index_key());

        let mut plain = match cipher::decrypt_bytes(&*index_key, &index_enc) {
            Ok(p) => p,
            Err(CipherError::AuthFailed) | Err(CipherError::InvalidFormat) => {
                return Err(VaultError::WrongPassphrase)
            }
            Err(e) => return Err(VaultError::Cipher(e)),
        };
        let index: Index =
            postcard::from_bytes(&plain).map_err(|e| VaultError::BadIndex(e.to_string()))?;
        plain.zeroize();
        index.validate().map_err(VaultError::BadIndex)?;

        Ok(Self {
            dir: dir.to_path_buf(),
            meta,
            master,
            index_key,
            index,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn meta(&self) -> &VaultMeta {
        &self.meta
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    pub fn save_index(&self) -> Result<(), VaultError> {
        let mut plain = serialize_index(&self.index)?;
        let enc = cipher::encrypt_bytes(&*self.index_key, &plain)?;
        plain.zeroize();
        atomic_write(&self.dir.join(INDEX_FILE), &enc)?;
        Ok(())
    }

    pub fn create_project(&mut self, name: &str) -> Result<ProjectId, VaultError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(VaultError::EmptyProjectName);
        }
        let id = self.index.next_project_id;
        self.index.next_project_id += 1;
        let now = now_ts();
        self.index.projects.push(Project {
            id,
            name: name.to_string(),
            created_at: now,
            updated_at: now,
        });
        self.save_index()?;
        Ok(id)
    }

    pub fn rename_project(&mut self, id: ProjectId, name: &str) -> Result<(), VaultError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(VaultError::EmptyProjectName);
        }
        let project = self.index.project_mut(id).ok_or(VaultError::ProjectNotFound)?;
        project.name = name.to_string();
        project.updated_at = now_ts();
        self.save_index()?;
        Ok(())
    }

    /// 删除项目：连同其下所有条目与 `.enc` 密文文件一并删除。
    pub fn delete_project(&mut self, id: ProjectId) -> Result<(), VaultError> {
        let pos = self
            .index
            .projects
            .iter()
            .position(|p| p.id == id)
            .ok_or(VaultError::ProjectNotFound)?;
        let item_ids: Vec<ItemId> = self
            .index
            .items
            .iter()
            .filter(|i| i.project_id == id)
            .map(|i| i.id)
            .collect();
        for iid in &item_ids {
            let path = self.item_path_for(*iid);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(VaultError::Io(e)),
            }
        }
        self.index.items.retain(|i| i.project_id != id);
        self.index.projects.remove(pos);
        self.save_index()?;
        Ok(())
    }

    pub fn item_path_for(&self, id: ItemId) -> PathBuf {
        self.dir.join(item_file_name(id))
    }

    pub fn item_tmp_path(&self, id: ItemId) -> PathBuf {
        self.dir.join(format!("{:08}.enc.tmp", id))
    }

    pub fn file_key_for(&self, id: ItemId) -> [u8; 32] {
        self.master.file_key(id)
    }

    /// 预分配条目 ID（递增 `next_item_id`，持久化发生在 `commit_new_item`）。
    pub fn allocate_item_id(&mut self) -> ItemId {
        let id = self.index.next_item_id;
        self.index.next_item_id += 1;
        id
    }

    pub fn commit_new_item(&mut self, item: MediaItem) -> Result<(), VaultError> {
        if self.index.project(item.project_id).is_none() {
            return Err(VaultError::ProjectNotFound);
        }
        if self.index.item(item.id).is_some() {
            return Err(VaultError::BadIndex(format!("条目 ID 重复: {}", item.id)));
        }
        if item.file_name != item_file_name(item.id) {
            return Err(VaultError::BadIndex("条目文件名不合法".to_string()));
        }
        let now = now_ts();
        if let Some(p) = self.index.project_mut(item.project_id) {
            p.updated_at = now;
        }
        self.index.items.push(item);
        self.save_index()?;
        Ok(())
    }

    /// 将一段明文媒体加密并作为一个新条目存入项目（用于测试 / 小数据）。
    pub fn add_item_plain(
        &mut self,
        project_id: ProjectId,
        kind: ItemKind,
        title: &str,
        duration_ms: u64,
        thumbnail_png: Option<Vec<u8>>,
        plain: &[u8],
    ) -> Result<MediaItem, VaultError> {
        if self.index.project(project_id).is_none() {
            return Err(VaultError::ProjectNotFound);
        }
        let id = self.allocate_item_id();
        let key = self.master.file_key(id);
        let enc = cipher::encrypt_bytes(&key, plain)?;
        let path = self.item_path_for(id);
        atomic_write(&path, &enc)?;
        let item = MediaItem {
            id,
            project_id,
            kind,
            title: title.to_string(),
            created_at: now_ts(),
            duration_ms,
            size_bytes: plain.len() as u64,
            file_name: item_file_name(id),
            thumbnail_png,
        };
        if let Err(e) = self.commit_new_item(item.clone()) {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        Ok(item)
    }

    pub fn delete_item(&mut self, id: ItemId) -> Result<(), VaultError> {
        let pos = self
            .index
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or(VaultError::ItemNotFound)?;
        let item = self.index.items.remove(pos);
        let path = self.item_path_for(id);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(VaultError::Io(e)),
        }
        if let Some(p) = self.index.project_mut(item.project_id) {
            p.updated_at = now_ts();
        }
        self.save_index()?;
        Ok(())
    }

    pub fn move_item(&mut self, id: ItemId, target_project: ProjectId) -> Result<(), VaultError> {
        if self.index.project(target_project).is_none() {
            return Err(VaultError::ProjectNotFound);
        }
        let old_project = {
            let item = self
                .index
                .items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or(VaultError::ItemNotFound)?;
            let old = item.project_id;
            item.project_id = target_project;
            old
        };
        let now = now_ts();
        if let Some(p) = self.index.project_mut(old_project) {
            p.updated_at = now;
        }
        if let Some(p) = self.index.project_mut(target_project) {
            p.updated_at = now;
        }
        self.save_index()?;
        Ok(())
    }

    pub fn read_item_enc(&self, id: ItemId) -> Result<Vec<u8>, VaultError> {
        if self.index.item(id).is_none() {
            return Err(VaultError::ItemNotFound);
        }
        Ok(fs::read(self.item_path_for(id))?)
    }

    /// 整体解密条目（小文件 / 首期整段进内存）。
    pub fn read_item_plain(&self, id: ItemId) -> Result<Vec<u8>, VaultError> {
        let enc = self.read_item_enc(id)?;
        let key = self.master.file_key(id);
        Ok(cipher::decrypt_bytes(&key, &enc)?)
    }

    /// 按块解密条目。
    pub fn read_item_chunk(&self, id: ItemId, chunk_index: usize) -> Result<Vec<u8>, VaultError> {
        let enc = self.read_item_enc(id)?;
        let key = self.master.file_key(id);
        Ok(cipher::decrypt_chunk(&key, &enc, chunk_index)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_vault_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vlogvault_test_{}_{}_{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn words() -> Vec<String> {
        ["origin", "pepper", "cloud", "river", "stone", "tiger", "moon", "pencil", "window"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn fast_params() -> KdfParams {
        KdfParams {
            algo: "argon2id".into(),
            mem_kib: 8 * 1024,
            iters: 1,
            parallelism: 1,
        }
    }

    #[test]
    fn create_open_wrong_passphrase() {
        let dir = temp_vault_dir("open");
        let vault = Vault::create_with_kdf(&dir, &words(), fast_params()).unwrap();
        assert!(dir.join("vault.meta").exists());
        assert!(dir.join("index.enc").exists());
        // vault.meta 不含密钥材料
        let meta_text = fs::read_to_string(dir.join("vault.meta")).unwrap();
        assert!(!meta_text.contains("key"));
        assert!(vault.index().projects.is_empty());

        let opened = Vault::open(&dir, &words()).unwrap();
        assert_eq!(opened.meta().salt, vault.meta().salt);

        let mut bad = words();
        bad[3] = "wrong".to_string();
        assert!(matches!(
            Vault::open(&dir, &bad),
            Err(VaultError::WrongPassphrase)
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_and_item_lifecycle() {
        let dir = temp_vault_dir("lifecycle");
        let mut vault = Vault::create_with_kdf(&dir, &words(), fast_params()).unwrap();
        let p1 = vault.create_project("  项目一  ").unwrap();
        assert_eq!(vault.index().project(p1).unwrap().name, "项目一");
        assert!(matches!(
            vault.create_project("   "),
            Err(VaultError::EmptyProjectName)
        ));
        let p2 = vault.create_project("项目二").unwrap();
        assert_ne!(p1, p2);

        let item = vault
            .add_item_plain(p1, ItemKind::Video, "带日期的视频", 5_000, None, b"plain-media")
            .unwrap();
        assert_eq!(item.project_id, p1);
        assert_eq!(item.file_name, format!("{:08}.enc", item.id));
        assert!(vault.item_path_for(item.id).exists());
        // 磁盘上不得出现明文
        let raw = fs::read(vault.item_path_for(item.id)).unwrap();
        assert!(!raw.windows(11).any(|w| w == b"plain-media"));

        assert_eq!(vault.index().items_of(p1).len(), 1);
        assert_eq!(vault.index().items_of(p2).len(), 0);
        assert_eq!(vault.index().total_duration_ms(p1), 5_000);

        // 重新打开后数据仍在
        let reopened = Vault::open(&dir, &words()).unwrap();
        assert_eq!(reopened.index().projects.len(), 2);
        assert_eq!(
            reopened.read_item_plain(item.id).unwrap(),
            b"plain-media".to_vec()
        );

        // 移动到另一个项目
        let mut vault = reopened;
        vault.move_item(item.id, p2).unwrap();
        assert_eq!(vault.index().items_of(p2).len(), 1);
        assert_eq!(vault.index().items_of(p1).len(), 0);

        // 删除项目级联删除条目与密文文件
        let file = vault.item_path_for(item.id);
        vault.delete_project(p2).unwrap();
        assert!(!file.exists());
        assert!(vault.index().items.is_empty());
        assert!(vault.index().project(p2).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_item_removes_file() {
        let dir = temp_vault_dir("delitem");
        let mut vault = Vault::create_with_kdf(&dir, &words(), fast_params()).unwrap();
        let p = vault.create_project("P").unwrap();
        let item = vault
            .add_item_plain(p, ItemKind::Audio, "录音", 1_000, None, b"audio")
            .unwrap();
        let path = vault.item_path_for(item.id);
        vault.delete_item(item.id).unwrap();
        assert!(!path.exists());
        assert!(vault.index().items.is_empty());
        assert!(matches!(
            vault.delete_item(item.id),
            Err(VaultError::ItemNotFound)
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_tamper_is_detected() {
        let dir = temp_vault_dir("tamper");
        let _vault = Vault::create_with_kdf(&dir, &words(), fast_params()).unwrap();
        let mut enc = fs::read(dir.join("index.enc")).unwrap();
        let last = enc.len() - 1;
        enc[last] ^= 0x01;
        fs::write(dir.join("index.enc"), &enc).unwrap();
        assert!(matches!(
            Vault::open(&dir, &words()),
            Err(VaultError::WrongPassphrase)
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vault_is_portable_across_directories() {
        let dir = temp_vault_dir("portable_src");
        let dst = temp_vault_dir("portable_dst");
        let mut vault = Vault::create_with_kdf(&dir, &words(), fast_params()).unwrap();
        let p = vault.create_project("可携带").unwrap();
        let item = vault
            .add_item_plain(p, ItemKind::Video, "v", 100, None, b"data")
            .unwrap();
        // 模拟拷贝保险箱文件夹到另一位置
        fs::create_dir_all(&dst).unwrap();
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), dst.join(entry.file_name())).unwrap();
        }
        let moved = Vault::open(&dst, &words()).unwrap();
        assert_eq!(moved.index().projects[0].name, "可携带");
        assert_eq!(moved.read_item_plain(item.id).unwrap(), b"data".to_vec());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dst);
    }
}
