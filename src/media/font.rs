use std::path::PathBuf;

/// 加载系统里支持中文的字体，返回 (字体文件字节, 集合索引)。
pub fn load_system_cjk_font() -> Option<(Vec<u8>, u32)> {
    let mut candidates: Vec<(PathBuf, u32)> = Vec::new();
    #[cfg(windows)]
    {
        let windir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let fonts = windir.join("Fonts");
        candidates.push((fonts.join("msyh.ttc"), 0));
        candidates.push((fonts.join("simhei.ttf"), 0));
        candidates.push((fonts.join("simsun.ttc"), 0));
        candidates.push((fonts.join("msyh.ttf"), 0));
        candidates.push((fonts.join("segoeui.ttf"), 0));
    }
    #[cfg(not(windows))]
    {
        candidates.push((PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"), 0));
        candidates.push((PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"), 0));
    }
    for (path, index) in candidates {
        if let Ok(bytes) = std::fs::read(&path) {
            if ab_glyph::FontVec::try_from_vec_and_index(bytes.clone(), index).is_ok() {
                return Some((bytes, index));
            }
        }
    }
    None
}
