use std::path::PathBuf;

fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        if let Some(rc_dir) = find_rc_dir() {
            res.set_toolkit_path(&rc_dir.to_string_lossy());
        }
        if let Err(e) = res.compile() {
            panic!("failed to embed Windows icon resource: {e}");
        }
    }
    println!("cargo:rerun-if-changed=assets/app.ico");
}

/// 在 Windows Kits 中定位与当前架构匹配的 rc.exe 目录，避免依赖注册表查询。
#[cfg(target_os = "windows")]
fn find_rc_dir() -> Option<PathBuf> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x64"
    } else {
        "x86"
    };
    let bases = [
        PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"),
        PathBuf::from(r"C:\Program Files\Windows Kits\10\bin"),
    ];
    for base in bases {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("10."))
            })
            .collect();
        versions.sort();
        versions.reverse();
        for v in versions {
            let dir = v.join(arch);
            if dir.join("rc.exe").is_file() {
                return Some(dir);
            }
        }
    }
    None
}
