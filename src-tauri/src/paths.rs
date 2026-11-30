//! 数据目录解析：完全沿用旧版 `lumina/config.py` 的规则。
//!
//! 顺序：
//! 1. 环境变量 `LUMINA_DATA_DIR`（测试 / 调试用）
//! 2. 指针文件 `<应用数据目录>/DanLume/data_dir.txt` 里写的路径（打包版的指针文件；
//!    Windows 是 `%LOCALAPPDATA%`，macOS 是 `~/Library/Application Support`，iOS 是 `~/Documents`）
//! 3. exe（或当前目录）同级的 `data\`
//! 4. 兜底：系统标准应用数据目录（见 `fallback_data_dir`）
use std::path::{Path, PathBuf};

/// 指针文件名（旧版打包版就用它指定真实数据目录）
const POINTER_DIR: &str = "DanLume";
const POINTER_FILE: &str = "data_dir.txt";

/// 指针文件所在的基础目录（各平台各归各的「应用数据」位置）。
///
/// * Windows：`%LOCALAPPDATA%`
/// * macOS：`~/Library/Application Support`
/// * iOS：`~/Documents`（沙箱内 HOME 即应用容器；配 `UIFileSharingEnabled` 后「文件」App 可见）
/// * 其它 Unix（Linux）：`$XDG_DATA_HOME` 或 `~/.local/share`
fn pointer_base() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library").join("Application Support"))
    }
    #[cfg(target_os = "ios")]
    {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents"))
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "ios")))]
    {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
    }
}

/// 读指针文件里的路径（不存在 / 读不出来就返回 None）
fn pointer_target() -> Option<PathBuf> {
    let base = pointer_base()?;
    let path = base.join(POINTER_DIR).join(POINTER_FILE);
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

/// 找不到任何显式指定时，最终兜底的数据目录。
///
/// * Windows 保持老行为：exe 同级 `data/`（便携版就靠这个）。
/// * 其它平台退回系统标准的应用数据目录（macOS/iOS 上 .app 包里是只读的，不能写 exe 同级）。
fn fallback_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("data")
    }
    #[cfg(not(target_os = "windows"))]
    {
        pointer_base()
            .map(|base| base.join(POINTER_DIR))
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// 当前应该用的数据目录
pub fn data_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("LUMINA_DATA_DIR") {
        let text = PathBuf::from(value);
        if !text.as_os_str().is_empty() {
            return text;
        }
    }
    if let Some(target) = pointer_target() {
        return target;
    }
    // exe 同级 data/（开发时是 target/debug/…，所以退到当前工作目录）
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let portable = base.join("data");
    if portable.exists() {
        return portable;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let here = cwd.join("data");
    if here.exists() {
        here
    } else {
        fallback_data_dir()
    }
}

/// 数据库文件
pub fn db_path() -> PathBuf {
    data_dir().join("lumina.db")
}

/// 确保数据目录存在
pub fn ensure_data_dir() -> PathBuf {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir
}
