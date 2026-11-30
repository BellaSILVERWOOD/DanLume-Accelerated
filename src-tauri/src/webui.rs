//! 内嵌网页版面板的后端支撑（对齐旧版 `web_panel.py`）。
//!
//! 旧版用 QtWebEngine 内嵌网页，Rust 版直接交给前端的 `<iframe>`——iframe 是普通 HTML 元素，
//! 不需要任何 Tauri 权限。这里只剩一件事后端才做得动：
//! 「被站点禁止嵌入（X-Frame-Options / CSP）时，用系统默认浏览器打开」。

/// 校验一个地址能不能打开（**纯函数**：不碰系统、不开浏览器，方便单测）
///
/// 只收 http / https：别的协议（file:、javascript:…）一律拒绝，
/// 免得设置里写错一行就变成「随便执行点什么」。
pub fn validate_url(url: &str) -> Result<&str, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("地址是空的：先在 设置 → AI → 网页版面板 里填一个 http(s) 地址".to_string());
    }
    let lower = trimmed.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("只支持 http / https 地址".to_string());
    }
    if trimmed.contains('\n') || trimmed.contains('\r') {
        return Err("地址里有换行，不打开".to_string());
    }
    Ok(trimmed)
}

/// 用系统默认浏览器打开一个 http(s) 地址。
///
/// Windows 上不再走 `cmd /C start "" "<url>"`：`std::process::Command` 会自己给参数加引号，
/// 于是那对人工加的引号变成了字面上的 `\"`，用户看到的是
/// 「Windows 找不到文件 '\https://…\ '」（2026-11-12 用户实测截图）。
/// 改成直接调 ShellExecuteW：参数原样交给系统，地址里的 `&` 也不会被当成命令分隔符。
pub fn open_url(url: &str) -> Result<(), String> {
    let trimmed = validate_url(url)?;
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb = HSTRING::from("open");
        let target = HSTRING::from(trimmed);
        // ShellExecuteW 的返回值 > 32 才算成功
        let code = unsafe { ShellExecuteW(None, &verb, &target, None, None, SW_SHOWNORMAL) };
        let raw = code.0 as isize;
        if raw <= 32 {
            return Err(format!("打不开系统浏览器（ShellExecute 返回 {raw}）"));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("打不开系统浏览器：{err}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "ios")))]
    {
        std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("打不开系统浏览器：{err}"))?;
        Ok(())
    }
    #[cfg(target_os = "ios")]
    {
        // iOS 沙箱不能 spawn 进程；链接交给应用内置的 WKWebView/iframe 打开即可。
        Err("iOS 上请在应用内置浏览器里打开这个链接".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只测**校验**，绝对不要在这几个用例里真调 `open_url`：
    /// 那会在用户桌面上弹浏览器（2026-11-12 用户：「干什么老在浏览器里访问 a.com」）。
    #[test]
    fn validate_rejects_non_http_urls() {
        for bad in [
            "",
            "   ",
            "file:///C:/Windows/System32",
            "javascript:alert(1)",
            "chat.deepseek.com",
        ] {
            assert!(validate_url(bad).is_err(), "{bad:?} 应该被拒绝");
        }
        // 换行要挡掉
        assert!(validate_url("https://a.com/\nx").is_err());
        // 带引号和 & 的地址不该被我们自己拦掉（现在没走 cmd，不需要人工加引号）
        assert!(validate_url("https://a.com/\"x").is_ok());
        assert!(validate_url("https://a.com/?a=1&b=2").is_ok());
        assert_eq!(
            validate_url("  https://elearning.fudan.edu.cn/courses/1  ").unwrap(),
            "https://elearning.fudan.edu.cn/courses/1"
        );
    }
}
