use serde::{Deserialize, Serialize};

pub type ProjectId = u32;
pub type ItemId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    Video,
    Audio,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::Video => "视频",
            ItemKind::Audio => "音频",
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, ItemKind::Video)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: ItemId,
    /// 每个条目必须属于且仅属于一个项目。
    pub project_id: ProjectId,
    pub kind: ItemKind,
    pub title: String,
    pub created_at: i64,
    pub duration_ms: u64,
    /// 媒体明文大小（编码后字节数）。
    pub size_bytes: u64,
    pub file_name: String,
    /// 加密索引内保存的小尺寸 PNG 缩略图（纯音频为 None）。
    pub thumbnail_png: Option<Vec<u8>>,
}

/// 加密索引：项目列表 + 条目列表，全部保存在 `index.enc` 中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    pub next_project_id: ProjectId,
    pub next_item_id: ItemId,
    pub projects: Vec<Project>,
    pub items: Vec<MediaItem>,
}

impl Default for Index {
    fn default() -> Self {
        Self::new()
    }
}

impl Index {
    pub fn new() -> Self {
        Self {
            next_project_id: 1,
            next_item_id: 1,
            projects: Vec::new(),
            items: Vec::new(),
        }
    }

    pub fn project(&self, id: ProjectId) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn project_mut(&mut self, id: ProjectId) -> Option<&mut Project> {
        self.projects.iter_mut().find(|p| p.id == id)
    }

    pub fn item(&self, id: ItemId) -> Option<&MediaItem> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn items_of(&self, project_id: ProjectId) -> Vec<&MediaItem> {
        let mut list: Vec<&MediaItem> = self
            .items
            .iter()
            .filter(|i| i.project_id == project_id)
            .collect();
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        list
    }

    pub fn total_duration_ms(&self, project_id: ProjectId) -> u64 {
        self.items
            .iter()
            .filter(|i| i.project_id == project_id)
            .map(|i| i.duration_ms)
            .sum()
    }

    /// 项目封面：取该项目下最新一条带缩略图的条目。
    pub fn cover_thumbnail(&self, project_id: ProjectId) -> Option<&[u8]> {
        let mut candidates: Vec<&MediaItem> = self
            .items
            .iter()
            .filter(|i| i.project_id == project_id && i.thumbnail_png.is_some())
            .collect();
        candidates.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        candidates
            .first()
            .and_then(|i| i.thumbnail_png.as_deref())
    }

    /// 校验索引内部一致性。
    pub fn validate(&self) -> Result<(), String> {
        let mut pids = std::collections::HashSet::new();
        for p in &self.projects {
            if !pids.insert(p.id) {
                return Err(format!("项目 ID 重复: {}", p.id));
            }
            if p.name.trim().is_empty() {
                return Err(format!("项目名称为空: {}", p.id));
            }
        }
        let mut iids = std::collections::HashSet::new();
        for it in &self.items {
            if !iids.insert(it.id) {
                return Err(format!("条目 ID 重复: {}", it.id));
            }
            if !pids.contains(&it.project_id) {
                return Err(format!("条目 {} 所属项目不存在", it.id));
            }
            if it.file_name != crate::vault::store::item_file_name(it.id) {
                return Err(format!("条目 {} 文件名不合法", it.id));
            }
        }
        Ok(())
    }
}
