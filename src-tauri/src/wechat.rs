//! 直接读微信聊天（对应旧版 `wechat_read.py` / `wechat.py`）：找窗口 → 截图 → 系统 OCR → 清洗。
//!
//! 为什么不用 UI Automation：微信 4.x（`Weixin.exe`）是自绘界面，UIA 里基本读不到文字，
//! 旧版试过之后改成「截图 + Windows 自带 OCR」。
//!
//! 为什么截图也交给 PowerShell：C# 的 `System.Drawing` 在那边现成可用，Rust 侧就不用为了
//! 一次截图去引 GDI 依赖；脚本用 `-EncodedCommand`（UTF-16LE + base64）传，路径走环境变量，
//! 这样中文和引号都不会被命令行切坏（旧版就是这么做的）。
use std::path::PathBuf;
use std::process::Command;

/// Windows 的 CREATE_NO_WINDOW：跑 PowerShell 不弹黑框
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 微信 4.x 是 Weixin.exe、老版是 WeChat.exe；窗口按「类名含 qwindow + 标题或类名带 Icon」认，
/// 不按进程名（最小化到托盘时 Process.MainWindowHandle 为 0，进程名也分不出哪个窗口是聊天）。

/// 截图 + OCR 的整段脚本（做完就把识别到的文字写进 `$env:DANLUME_WECHAT_TXT`）
const GRAB_SCRIPT: &str = r##"
$ErrorActionPreference = "Stop"
$png = $env:DANLUME_WECHAT_PNG
$txt = $env:DANLUME_WECHAT_TXT

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class DanLumeGrab {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
}
"@

$proc = $null
foreach ($name in @("Weixin", "WeChat")) {
  $found = Get-Process -Name $name -ErrorAction SilentlyContinue |
    Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
  if ($found -ne $null) { $proc = $found; break }
}
if ($proc -eq $null) { Write-Output "NO_WINDOW"; exit 3 }

$hwnd = $proc.MainWindowHandle
$rect = New-Object DanLumeGrab+RECT
[DanLumeGrab]::GetWindowRect($hwnd, [ref]$rect) | Out-Null
$w = $rect.Right - $rect.Left
$h = $rect.Bottom - $rect.Top
# 最小化时窗口矩形会跑到 -32000 那种地方，尺寸也不对
if ($w -lt 300 -or $h -lt 300 -or $rect.Left -lt -10000 -or $rect.Top -lt -10000) {
  Write-Output "BAD_SIZE"; exit 4
}

$scale = 1.0
try {
  $dpi = [DanLumeGrab]::GetDpiForWindow($hwnd)
  if ($dpi -gt 0) { $scale = $dpi / 96.0 }
} catch { }

$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
[DanLumeGrab]::PrintWindow($hwnd, $hdc, 2) | Out-Null
$g.ReleaseHdc($hdc)
$g.Dispose()

# 左边是会话列表、上面是标题、下面是输入框，只要中间的消息区
$parts = New-Object System.Collections.ArrayList
[void]$parts.Add([pscustomobject]@{ n = "msg";    x0 = (340 * $scale) + 6; y0 = 52 * $scale; x1 = [double]$w; y1 = [double]($h - (62 * $scale)) })
[void]$parts.Add([pscustomobject]@{ n = "title";  x0 = 0.30 * $w; y0 = 0.0;  x1 = 1.0 * $w; y1 = 0.12 * $h })
[void]$parts.Add([pscustomobject]@{ n = "bottom"; x0 = 0.30 * $w; y0 = 0.35 * $h; x1 = 1.0 * $w; y1 = 0.93 * $h })
foreach ($part in $parts) {
  $name = $part.n
  $x0 = [int]$part.x0
  $y0 = [int]$part.y0
  $x1 = [int]$part.x1
  $y1 = [int]$part.y1
  # 方框要留在窗口里：收窄，不挪动（坐标相对窗口还是对的）
  $x0 = [Math]::Max(0, $x0); $y0 = [Math]::Max(0, $y0)
  $x1 = [Math]::Min($w, [Math]::Max($x0 + 1, $x1)); $y1 = [Math]::Min($h, [Math]::Max($y0 + 1, $y1))
  $cw = $x1 - $x0
  $ch = $y1 - $y0
  if ($name -eq "msg" -and ($cw -lt 80 -or $ch -lt 60)) { Write-Output "BAD_CROP"; exit 5 }
  if ($cw -lt 8 -or $ch -lt 8) { continue }

  $crop = New-Object System.Drawing.Bitmap $cw, $ch
  $cg = [System.Drawing.Graphics]::FromImage($crop)
  $cg.DrawImage($bmp, (New-Object System.Drawing.Rectangle 0, 0, $cw, $ch),
    (New-Object System.Drawing.Rectangle $x0, $y0, $cw, $ch), [System.Drawing.GraphicsUnit]::Pixel)
  $cg.Dispose()

  # 放大 2 倍：小字 OCR 更稳
  $big = New-Object System.Drawing.Bitmap ($cw * 2), ($ch * 2)
  $bg = [System.Drawing.Graphics]::FromImage($big)
  $bg.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $bg.DrawImage($crop, 0, 0, ($cw * 2), ($ch * 2))
  $bg.Dispose()
  $big.Save(($png -replace '\.png$', ("-" + $name + ".png")), [System.Drawing.Imaging.ImageFormat]::Png)
  $big.Dispose()
  $crop.Dispose()
}
$bmp.Dispose()

# ---- Windows OCR（和中日韩语言包一起装的，不用第三方库）
Add-Type -AssemblyName System.Runtime.WindowsRuntime | Out-Null
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType = WindowsRuntime]
$null = [Windows.Globalization.Language, Windows.Foundation, ContentType = WindowsRuntime]
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
  $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
  $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($op, $resultType) {
  $asTask = $asTaskGeneric.MakeGenericMethod($resultType)
  $task = $asTask.Invoke($null, @($op))
  $task.Wait(-1) | Out-Null
  $task.Result
}
$engine = $null
foreach ($tag in @("zh-Hans-CN", "zh-Hans", "en-US")) {
  try {
    $lang = New-Object Windows.Globalization.Language $tag
    $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($lang)
  } catch { $engine = $null }
  if ($engine -ne $null) { break }
}
if ($engine -eq $null) {
  $engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
}
if ($engine -eq $null) { Write-Output "NO_ENGINE"; exit 2 }

foreach ($name in @("msg", "title", "bottom")) {
  $partPng = $png -replace '\.png$', ("-" + $name + ".png")
  if (-not (Test-Path $partPng)) { continue }
  $outTxt = $txt -replace '\.txt$', ("-" + $name + ".txt")
  $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($partPng)) ([Windows.Storage.StorageFile])
  $stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
  $decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
  $bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
  $result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
  $lines = New-Object System.Collections.Generic.List[string]
  foreach ($line in $result.Lines) { $lines.Add($line.Text) }
  [System.IO.File]::WriteAllText($outTxt, ($lines -join "`n"), (New-Object System.Text.UTF8Encoding $false))
  $stream.Dispose()
  if ($name -eq "msg") { Write-Output ("OK " + $lines.Count) }
}
"##;

/// PowerShell 可执行文件（找不到就算了）
fn powershell_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(root) = std::env::var_os("SystemRoot") {
        let root = PathBuf::from(root);
        candidates.push(root.join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe"));
        candidates.push(root.join("SysWOW64").join("WindowsPowerShell").join("v1.0").join("powershell.exe"));
    }
    candidates.push(PathBuf::from("powershell.exe"));
    candidates.into_iter().find(|path| {
        if path.components().count() == 1 {
            true // 交给 PATH 去找
        } else {
            path.exists()
        }
    })
}

/// 这台机器能不能直读微信（有没有 PowerShell）
pub fn available() -> bool {
    powershell_path().is_some()
}

/// 按「类名 + 标题」找微信顶层窗口 —— 同样不看可见性。
///
/// 最小化到托盘时 `MainWindowHandle` 是 0、`IsWindowVisible` 是假，但句柄还在；
/// 截图走 `PrintWindow`，隐藏窗口也画得出来，所以先找出来还原一下再截。
/// `SW_SHOW` + `SetForegroundWindow` 之后等 0.6 秒让微信画完。
const RESTORE_SCRIPT: &str = r##"
$ErrorActionPreference = "Stop"
if (-not ("DanLumeWin" -as [type])) {
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class DanLumeWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  public static IntPtr Find() {
    IntPtr hit = IntPtr.Zero;
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      if (hit != IntPtr.Zero) { return true; }
      var c = new StringBuilder(256); GetClassName(h, c, 256);
      var t = new StringBuilder(256); GetWindowText(h, t, 256);
      string cls = c.ToString().ToLowerInvariant();
      if (cls.Contains("qwindow") && (t.ToString().Contains("微信") || cls.Contains("qwindowicon"))) { hit = h; }
      return true;
    }, IntPtr.Zero);
    return hit;
  }
  /// 已经露在外面、也没最小化 → 不用动
  public static bool OnScreen(IntPtr h) { return IsWindowVisible(h) && !IsIconic(h); }
}
"@
}
$h = [DanLumeWin]::Find()
if ($h -eq [IntPtr]::Zero) { Write-Output "NO_FRAME"; exit 3 }
# 已经露在外面、没最小化就不动它（不打扰用户）
if ([DanLumeWin]::OnScreen($h)) { Write-Output "VISIBLE"; exit 0 }
try { [void][System.Reflection.Assembly]::LoadWithPartialName("System.Windows.Forms") } catch { }
# ALT 一下：Windows 只让"刚按过键"的进程抢前台
try { [System.Windows.Forms.SendKeys]::SendWait("%") } catch { }
[DanLumeWin]::ShowWindow($h, 9) | Out-Null
[DanLumeWin]::ShowWindow($h, 5) | Out-Null
[DanLumeWin]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 600
Write-Output "RESTORED"
"##;

fn temp_file(prefix: &str, ext: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|one| one.as_millis())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("danlume-wechat-{prefix}-{stamp}.{ext}"))
}

/// `danlume-wechat-shot-<ts>.ext` → `danlume-wechat-shot-<ts><suffix>`（和脚本里 `-replace '\.png$'` 同一规矩）
fn with_suffix(path: &std::path::Path, suffix: &str) -> PathBuf {
    let text = path.to_string_lossy();
    let base = match text.rfind('.') {
        Some(dot) if dot > 0 => &text[..dot],
        _ => &text[..],
    };
    PathBuf::from(format!("{base}{suffix}"))
}

/// 脚本会写出的全部临时文件（三块图 + 三块文字），用完一起删
fn part_paths(png: &std::path::Path, txt: &std::path::Path) -> Vec<PathBuf> {
    let mut out = vec![png.to_path_buf(), txt.to_path_buf()];
    for name in ["msg", "title", "bottom"] {
        out.push(with_suffix(png, &format!("-{name}.png")));
        out.push(with_suffix(txt, &format!("-{name}.txt")));
    }
    out
}

/// 把脚本按 UTF-16LE + base64 打包（PowerShell 的 `-EncodedCommand` 格式）
fn encode_command(script: &str) -> String {
    use base64::Engine;
    let mut bytes: Vec<u8> = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// 跑一段 PowerShell 脚本，返回 stdout（和 `grab_current_chat` 同一条路）
fn run_script(script: &str) -> Result<String, String> {
    let exe = powershell_path().ok_or_else(|| "这台机器找不到 PowerShell".to_string())?;
    let encoded = encode_command(script);
    let mut command = Command::new(exe);
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|exc| format!("叫不动 PowerShell：{exc}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// 微信窗口不在前台/在托盘里时先还原（用户 2026-12-12 报「微信明明开着却提示没找到窗口」）
///
/// 只做「找窗口 + 还原」，找不到窗口不算错（交给后面截图脚本报 NO_WINDOW）。
fn restore_window_if_hidden() {
    match run_script(RESTORE_SCRIPT) {
        Ok(out) => {
            if out.contains("RESTORED") {
                eprintln!("[wechat] 微信窗口在托盘里/被最小化，已先还原再截图");
            }
        }
        Err(exc) => eprintln!("[wechat] 还原微信窗口没跑起来：{exc}"),
    }
}

/// 截当前微信聊天窗口并识别成文字（窗口在后台也能用，不抢焦点）
///
/// 失败返回一句人能看懂的话（找不到窗口 / 没 OCR 引擎 / 没识别出字）。
pub fn grab_current_chat() -> Result<String, String> {
    restore_window_if_hidden();
    let shot = capture_parts()?;
    if let Some(detail) = &shot.error {
        return Err(detail.clone());
    }
    let raw = shot.msg;
    if raw.trim().is_empty() {
        let detail = shot.stdout.chars().take(200).collect::<String>();
        return Err(format!(
            "截到图了但没识别出文字（聊天窗口是不是空着？）{}",
            if detail.trim().is_empty() { String::new() } else { format!("（{detail}）") }
        ));
    }
    let text = normalize(&raw);
    if text.trim().is_empty() {
        return Err("只识别到界面上的固定文字（搜索 / 通讯录之类），换个聊天试试".to_string());
    }
    Ok(text)
}

/// 微信窗口截图并 OCR 的区域
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    /// 中间的消息区（已 OCR、未清洗）
    pub msg: String,
    /// 会话标题（对方名字 / 群名）
    pub title: String,
    /// 对话下半部分（发完消息后核对用）
    pub bottom: String,
    /// 截图脚本的原始 stdout
    pub stdout: String,
    /// 已经翻译成人话的失败原因
    pub error: Option<String>,
}

/// 截微信窗口 → 分三块 OCR（消息区 / 标题 / 下半部分）。还原窗口、找窗口都在这做。
fn capture_parts() -> Result<Snapshot, String> {
    let exe = powershell_path().ok_or_else(|| "这台机器找不到 PowerShell".to_string())?;
    let png = temp_file("shot", "png");
    let txt = temp_file("text", "txt");
    let encoded = encode_command(GRAB_SCRIPT);
    let mut command = Command::new(exe);
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ]);
    command.env("DANLUME_WECHAT_PNG", &png);
    command.env("DANLUME_WECHAT_TXT", &txt);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|exc| format!("叫不动 PowerShell：{exc}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let mut shot = Snapshot { stdout, ..Default::default() };

    for (marker, reason) in [
        ("NO_WINDOW", "没找到微信窗口（微信没登录、或还停在登录/扫码页？先把微信打开、点开一个聊天）"),
        ("NO_ENGINE", "系统没有中文 OCR 引擎（设置 → 时间和语言 → 语言 → 中文 → 可选功能里的「光学字符识别」）"),
        ("BAD_SIZE", "微信窗口被最小化了（或太小）：先把微信打开、点开一个聊天，把窗口拉到正常大小再读"),
        ("BAD_CROP", "微信窗口太小，截不出聊天区域：把窗口拉大一点再读"),
    ] {
        if shot.stdout.contains(marker) {
            shot.error = Some(reason.to_string());
        }
    }
    // 先把三块文字读出来，再删临时文件（和旧版一样，不留垃圾）
    shot.msg = std::fs::read_to_string(with_suffix(&txt, "-msg.txt")).unwrap_or_default();
    shot.title = std::fs::read_to_string(with_suffix(&txt, "-title.txt")).unwrap_or_default();
    shot.bottom = std::fs::read_to_string(with_suffix(&txt, "-bottom.txt")).unwrap_or_default();
    for path in part_paths(&png, &txt) {
        let _ = std::fs::remove_file(path);
    }
    Ok(shot)
}

/// 读剪贴板（直读失败时的退路：用户自己右键「复制」消息）
pub fn clipboard_text() -> Result<String, String> {
    let exe = powershell_path().ok_or_else(|| "这台机器找不到 PowerShell".to_string())?;
    let mut command = Command::new(exe);
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        "Get-Clipboard -Raw",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|exc| format!("读剪贴板失败：{exc}"))?;
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    if text.trim().is_empty() {
        return Err("剪贴板是空的".to_string());
    }
    Ok(normalize(&text))
}

/// 界面上的固定文案 / 噪声行（OCR 会读到，但不是消息）
const NOISE: [&str; 15] = [
    "search", "hide pinned chats", "hold mouse to input by voice", "send", "todolist",
    "favorites", "file transfer", "contacts", "moments", "channels", "微信", "通讯录",
    "收藏", "搜索", "发送",
];

/// 屏幕上别的窗口压过来时 OCR 到的无关文字
const JUNK_WORDS: [&str; 12] = [
    "缓存命中", "未缓存命中", "缓存读取", "token", "input tokens", "output tokens",
    "消耗", "余额", "thinking", "小程序", "文件传输助手", "朋友圈",
];

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x3400..=0x9fff | 0x3000..=0x303f | 0xff00..=0xffef)
}

/// 去中文之间的空格、丢时间戳和界面噪声（照旧版 `wechat_read.normalize`）
pub fn normalize(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim().to_string();
        if line.is_empty() {
            continue;
        }
        // 中文之间被 OCR 插进去的空格
        let mut squeezed = String::with_capacity(line.len());
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == ' ' {
                // 前后都是中文 → 丢掉这个空格
                let prev = squeezed.chars().last();
                let next = chars.clone().find(|one| *one != ' ');
                let drop_space = matches!((prev, next), (Some(a), Some(b)) if is_cjk(a) && is_cjk(b));
                if drop_space {
                    continue;
                }
                squeezed.push(ch);
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
            } else {
                squeezed.push(ch);
            }
        }
        line = squeezed.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let lowered = line.to_lowercase();
        if NOISE.contains(&lowered.as_str()) {
            continue;
        }
        if JUNK_WORDS.iter().any(|word| lowered.contains(&word.to_lowercase())) {
            continue;
        }
        // 纯时间 / 纯日期
        let time_only = line
            .chars()
            .all(|ch| ch.is_ascii_digit() || "：: -/.年月日时分".contains(ch));
        if time_only {
            continue;
        }
        if line.chars().count() <= 1 {
            continue;
        }
        // 汉字太少、又不像一句英文短语的，当噪声丢掉
        let cjk = line.chars().filter(|one| is_cjk(*one)).count();
        if cjk < 2 {
            let letters = line.chars().filter(|one| one.is_ascii_alphabetic()).count();
            if !(letters >= 4 && !line.contains(' ')) {
                continue;
            }
        }
        out.push(line);
    }
    out.join("\n")
}

// ---------------------------------------------------------------- 发微信（J2-5）

/// 会话标题框的 OCR 结果 → 标题文字（和旧版 `current_chat_title` 一样取第一行非空）
pub fn first_line(text: &str) -> String {
    text.lines()
        .map(|one| one.trim())
        .find(|one| !one.is_empty())
        .unwrap_or("")
        .to_string()
}

/// 「想发给的人」和「现在打开的会话标题」对不对得上（照旧版 `_title_matches`）
///
/// 去掉空白、不分大小写后互相包含 → 认。否则只放宽**一个字**的 OCR 差错：
/// 两组字去重后长度最多差 1，且公共字占比取两个方向里小的那个 ≥ 60%
/// （「张老师」→「张老帅」认；「张老师」→「我的老师张伟」这种多出一截的不认）。
pub fn title_matches(want: &str, got: &str) -> bool {
    let squeeze = |text: &str| -> String {
        text.chars()
            .filter(|ch| !ch.is_whitespace() && *ch != '\u{3000}')
            .flat_map(|ch| ch.to_lowercase())
            .collect()
    };
    let (left, right) = (squeeze(want), squeeze(got));
    if right.is_empty() || left.is_empty() {
        return false;
    }
    if left.contains(&right) || right.contains(&left) {
        return true;
    }
    let chars_a: std::collections::HashSet<char> = left.chars().collect();
    let chars_b: std::collections::HashSet<char> = right.chars().collect();
    let shared = chars_a.intersection(&chars_b).count() as f64;
    let ratio = (shared / chars_a.len() as f64).min(shared / chars_b.len() as f64);
    chars_a.len().abs_diff(chars_b.len()) <= 1 && ratio >= 0.6
}

/// 去掉空白、标点，只留字母数字和汉字（比对「消息发出去没有」用）
fn compact(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric() || is_cjk(*ch))
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

/// 发出去的那段内容有没有出现在「下半屏 OCR」里（取前 6 个字比对，OCR 错字也能容忍个大概）
pub fn text_appears(sent: &str, ocr: &str) -> bool {
    let want: String = compact(sent).chars().take(6).collect();
    !want.is_empty() && compact(ocr).contains(&want)
}

// 整个窗口 / 会话标题 / 输入框（都是相对窗口的比例，照旧版 wechat_send）
const SEND_SCRIPT: &str = r##"
$ErrorActionPreference = "Stop"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class DanLumeSend {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  public static IntPtr Find() {
    IntPtr hit = IntPtr.Zero;
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      if (hit != IntPtr.Zero) { return true; }
      var c = new StringBuilder(256); GetClassName(h, c, 256);
      var t = new StringBuilder(256); GetWindowText(h, t, 256);
      string cls = c.ToString().ToLowerInvariant();
      if (cls.Contains("qwindow") && (t.ToString().Contains("微信") || cls.Contains("qwindowicon"))) { hit = h; }
      return true;
    }, IntPtr.Zero);
    return hit;
  }
  public static void Key(byte vk, bool up) { keybd_event(vk, 0, up ? 2u : 0u, UIntPtr.Zero); }
  public static void Combo(byte mod, byte vk) { Key(mod, false); Key(vk, false); keybd_event(vk, 0, 2, UIntPtr.Zero); Key(mod, true); }
  public static void Click(int x, int y) {
    SetCursorPos(x, y); System.Threading.Thread.Sleep(80);
    mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(40);
    mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(120);
  }
}
"@
Add-Type -AssemblyName System.Windows.Forms

$h = [DanLumeSend]::Find()
if ($h -eq [IntPtr]::Zero) { Write-Output "NO_WINDOW"; exit 3 }
# 提到前台：先 ALT 解锁，再先最小化后还原（窗口被挡在别的窗口后面时也能真到最前）
try { [System.Windows.Forms.SendKeys]::SendWait("%") } catch { }
if ([DanLumeSend]::IsIconic($h)) { [DanLumeSend]::ShowWindow($h, 9) | Out-Null }
else { [DanLumeSend]::ShowWindow($h, 6) | Out-Null; Start-Sleep -Milliseconds 250; [DanLumeSend]::ShowWindow($h, 9) | Out-Null }
[DanLumeSend]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 400
if (-not ([DanLumeSend]::GetForegroundWindow() -eq $h)) { Write-Output "NO_FOCUS"; exit 4 }

$r = New-Object DanLumeSend+RECT
[DanLumeSend]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.Right - $r.Left
$ht = $r.Bottom - $r.Top

  $mode = $env:DANLUME_WECHAT_MODE
  if ($mode -eq "preview") {
    # Ctrl+F 搜索联系人 → 粘贴名字 → 回车
    [DanLumeSend]::Combo(0x11, 0x46)          # Ctrl+F
    Start-Sleep -Milliseconds 350
    [DanLumeSend]::Combo(0x11, 0x41)          # Ctrl+A 清掉上次的搜索词
    [DanLumeSend]::Combo(0x11, 0x56)          # Ctrl+V
    Start-Sleep -Milliseconds 700
    [DanLumeSend]::Key(0x0D, false); [DanLumeSend]::Key(0x0D, true)   # Enter
    Start-Sleep -Milliseconds 900
    Write-Output "SEARCHED"
  } elseif ($mode -eq "send") {
    # 只粘贴、不按回车：回车由 Rust 那边确认「窗口还是微信在前台」之后单独发，
    # 这样焦点被别的窗口抢走时不会把内容敲进别处
    $x = [int]($r.Left + $w * 0.62)
    $y = [int]($r.Top + $ht * 0.90)
    [DanLumeSend]::Click($x, $y)
    [DanLumeSend]::Combo(0x11, 0x41)          # Ctrl+A
    [DanLumeSend]::Key(0x08, false); [DanLumeSend]::Key(0x08, true)   # Backspace 清空输入框
    Start-Sleep -Milliseconds 150
    [DanLumeSend]::Combo(0x11, 0x56)          # Ctrl+V
    Start-Sleep -Milliseconds 300
  } else {
    Write-Output "BAD_MODE"; exit 5
  }
"##;

/// 单独敲一下回车（只在微信仍是前台窗口时才敲）
const ENTER_SCRIPT: &str = r##"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class DanLumeEnter {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  public static IntPtr Foreground() { return GetForegroundWindow(); }
  public static string ClassOf(IntPtr h) { var c = new StringBuilder(256); GetClassName(h, c, 256); return c.ToString().ToLowerInvariant(); }
}
"@
$h = [DanLumeEnter]::Foreground()
if (-not ([DanLumeEnter]::ClassOf($h)).Contains("qwindow")) { Write-Output "NOT_WECHAT"; exit 7 }
[DanLumeEnter]::keybd_event(0x0D, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 40
[DanLumeEnter]::keybd_event(0x0D, 0, 2, [UIntPtr]::Zero)
Write-Output "ENTERED"
"##;

/// 通过系统剪贴板执行一段脚本（内容经剪贴板粘贴，中文和 emoji 都不会乱）
///
/// `mode` 写进 `DANLUME_WECHAT_MODE`，脚本据此走「搜索会话」或「点击输入框粘贴」。
fn run_with_clipboard(script: &str, clipboard: &str, mode: &str) -> Result<String, String> {
    let exe = powershell_path().ok_or_else(|| "这台机器找不到 PowerShell".to_string())?;
    // 先把内容放进剪贴板（Set-Clipboard 收 UTF-8 输入）
    let set = format!("Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')))",
        {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(clipboard.as_bytes())
        });
    let mut command = Command::new(&exe);
    command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &set]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.output().map_err(|exc| format!("写剪贴板失败：{exc}"))?;
    let encoded = encode_command(script);
    let mut command = Command::new(exe);
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ]);
    command.env("DANLUME_WECHAT_MODE", mode);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|exc| format!("叫不动 PowerShell：{exc}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// 读剪贴板原文（含换行；用作发送前的备份）
fn clipboard_raw() -> String {
    let Some(exe) = powershell_path() else {
        return String::new();
    };
    let mut command = Command::new(exe);
    command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "Get-Clipboard -Raw"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_string())
        .unwrap_or_default()
}

/// 剪贴板内容的备份/还原脚本（发完把用户原来的剪贴板还回去）
fn restore_clipboard(saved: &str) {
    if saved.is_empty() {
        return;
    }
    use base64::Engine;
    let restore = format!("Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')))",
        base64::engine::general_purpose::STANDARD.encode(saved.as_bytes()));
    if let Some(exe) = powershell_path() {
        let mut command = Command::new(exe);
        command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &restore]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = command.output();
    }
}

/// 发消息前/后的结果（前端据此显示）
#[derive(Debug, Clone)]
pub struct SendResult {
    pub ok: bool,
    pub step: &'static str,
    pub detail: String,
    /// 打开的那个会话的标题（OCR 读到的）
    pub title: String,
}

impl SendResult {
    fn fail(step: &'static str, detail: impl Into<String>, title: &str) -> Self {
        SendResult { ok: false, step, detail: detail.into(), title: title.to_string() }
    }
    fn good(step: &'static str, detail: impl Into<String>, title: &str) -> Self {
        SendResult { ok: true, step, detail: detail.into(), title: title.to_string() }
    }
}

/// 脚本失败标记 → 人话
fn script_failure(stdout: &str) -> Option<&'static str> {
    if stdout.contains("NO_WINDOW") {
        Some("没找到微信窗口（微信没登录、或还停在登录/扫码页）")
    } else if stdout.contains("NO_FOCUS") {
        Some("微信没能提到前台（可能被别的窗口挡住了），再试一次")
    } else if stdout.contains("FAILED") || stdout.contains("BAD_MODE") {
        Some("模拟按键没跑完（脚本报错），这次没发")
    } else {
        None
    }
}

/// 只搜索并打开会话、读标题：**不发任何消息**（用户的确认步骤）
pub fn preview(name: &str) -> SendResult {
    let name = name.trim();
    if name.is_empty() {
        return SendResult::fail("check", "先填联系人 / 群名", "");
    }
    if let Err(exc) = run_with_clipboard(SEND_SCRIPT, name, "preview") {
        return SendResult::fail("script", exc, "");
    }
    let shot = match capture_parts() {
        Ok(one) => one,
        Err(exc) => return SendResult::fail("script", exc, ""),
    };
    if let Some(reason) = shot.error.as_deref().or(script_failure(&shot.stdout)) {
        return SendResult::fail("window", reason, "");
    }
    let title = first_line(&shot.title);
    if title_matches(name, &title) {
        SendResult::good("preview", format!("已打开「{title}」，核对无误就可以发送"), &title)
    } else {
        SendResult::fail(
            "title",
            format!("打开的会话是「{}」，和「{name}」对不上，已中止", if title.is_empty() { "读不到" } else { &title }),
            &title,
        )
    }
}

/// 实验：不靠输入焦点，直接往微信窗口投递窗口消息（PostMessage）把文字打进当前会话
///
/// 只给诊断用例用（`DANLUME_WECHAT_POSTMSG=1` + `DANLUME_WECHAT_TEST_TEXT=…`）。
#[cfg(windows)]
fn post_message_send(text: &str) -> Result<String, String> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, PostMessageW, SetForegroundWindow, WM_CHAR,
    };
    unsafe extern "system" fn pick(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let slot = &mut *(lparam.0 as *mut Option<HWND>);
        if slot.is_none() {
            let mut class = [0u16; 256];
            let n = GetClassNameW(hwnd, &mut class);
            let class = String::from_utf16_lossy(&class[..n.max(0) as usize]).to_lowercase();
            if class.contains("qwindowicon") {
                *slot = Some(hwnd);
            }
        }
        BOOL(1)
    }
    let mut slot: Option<HWND> = None;
    unsafe {
        let _ = EnumWindows(Some(pick), LPARAM(&mut slot as *mut Option<HWND> as isize));
    }
    let hwnd = slot.ok_or_else(|| "找不到微信聊天窗口".to_string())?;
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    for unit in text.encode_utf16() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CHAR, WPARAM(unit as usize), LPARAM(1));
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    Ok(format!("投递了 {} 个字符（没按回车，不会发出去）", text.chars().count()))
}

#[cfg(not(windows))]
fn post_message_send(_text: &str) -> Result<String, String> {
    Err("只有 Windows 能投递窗口消息".to_string())
}

/// 真正发一条。`expect` 是预览时读到的标题，发送前再核一次（防发错人）
pub fn send(name: &str, text: &str, expect: &str) -> SendResult {
    let text = text.trim();
    if text.is_empty() {
        return SendResult::fail("check", "内容是空的", "");
    }
    // 发之前先看一眼当前打开的是不是那个人（不再搜索，避免改了用户正在看的会话）
    let before = match capture_parts() {
        Ok(one) => one,
        Err(exc) => return SendResult::fail("script", exc, ""),
    };
    if let Some(reason) = before.error.as_deref() {
        return SendResult::fail("window", reason, "");
    }
    let title = first_line(&before.title);
    // 预览时读到的标题必须和现在一样（防「预览的是 A、发的时候切到了 B」）；
    // 标题本身已经在预览那一步和名字核对过，这里不拿名字再核一遍——
    // 否则用户先在预览里确认了改过名的群，发送时又会被名字挡住。
    let right_title = if expect.trim().is_empty() {
        title_matches(name, &title)
    } else {
        expect.trim() == title
    };
    if !right_title {
        return SendResult::fail(
            "title",
            format!("当前会话是「{}」，不是「{name}」，没有发送", if title.is_empty() { "读不到" } else { &title }),
            &title,
        );
    }
    let saved = clipboard_raw();
    // 只粘贴；「回车」单独一步，先确认前台还是微信（焦点被抢走时绝不乱敲）
    let pasted = match run_with_clipboard(SEND_SCRIPT, text, "send") {
        Ok(out) => script_failure(&out).is_none(),
        Err(_) => false,
    };
    if !pasted {
        restore_clipboard(&saved);
        return SendResult::fail("send", "粘贴这一步没跑完，这次没发", &title);
    }
    let entered = run_script(ENTER_SCRIPT)
        .map(|out| out.contains("ENTERED"))
        .unwrap_or(false);
    if !entered {
        // 已经粘进输入框但没发：把用户的剪贴板还回去，内容留在输入框里由用户决定
        restore_clipboard(&saved);
        return SendResult::fail(
            "focus",
            "内容已经粘进微信输入框，但窗口不在前台，所以没有按回车——请切到微信自己确认后发送",
            &title,
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(600));
    let after = capture_parts().unwrap_or_default();
    restore_clipboard(&saved);
    if text_appears(text, &after.bottom) {
        SendResult::good("sent", format!("已发送给「{title}」"), &title)
    } else {
        SendResult::good(
            "sent-unverified",
            format!("已发给「{title}」，但屏幕上没核对到内容，请自己看一眼"),
            &title,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_drops_ui_noise_and_timestamps() {
        let raw = "10:24\nSearch\n张老师: 明天下午三点开会\n张三  李四\nSend\n文件传输助手\n";
        let text = normalize(raw);
        assert_eq!(text, "张老师: 明天下午三点开会\n张三李四", "实际：{text:?}");
    }

    #[test]
    fn normalize_keeps_english_phrases() {
        let raw = "Hello\nok\nmeeting moved to 3pm\n";
        let text = normalize(raw);
        // 和旧版一致：汉字少于 2 个时，只有「连着写、≥4 字母」的英文词才留下
        // （带空格的英文句子旧版也丢，这里不为了一句话改行为）
        assert_eq!(text, "Hello", "实际：{text:?}");
    }

    #[test]
    fn encodes_utf16le_for_powershell() {
        let encoded = encode_command("-Command");
        // "-Command" 的 UTF-16LE 再 base64：LQBDAG8AbQBtAGEAbgBkAA==
        assert_eq!(encoded, "LQBDAG8AbQBtAGEAbgBkAA==");
    }

    /// 真读一次当前微信聊天（默认跳过：要开微信 + 中文 OCR）
    /// `cargo test wechat::tests::reads_real_wechat -- --ignored --test-threads=1 --nocapture`
    #[test]
    #[ignore = "需要微信开着，并装好中文 OCR"]
    fn reads_real_wechat() {
        if !available() {
            println!("这台机器没有 PowerShell，跳过");
            return;
        }
        match grab_current_chat() {
            Ok(text) => println!("识别出 {} 行；前 60 字：{}", text.lines().count(), text.chars().take(60).collect::<String>()),
            Err(exc) => println!("读取没成功（可能是没打开聊天）：{exc}"),
        }
    }

    #[test]
    fn title_matches_exact_and_rough() {
        assert!(title_matches("张老师", "张老师"));
        assert!(title_matches("张老师", " 张 老 师 "), "OCR 插空格也要认");
        assert!(title_matches("2026 线性代数通知群", "2026线性代数通知群"));
        assert!(title_matches("张老师", "张老帅"), "OCR 三个字错一个字，按 60% 放宽");
        assert!(!title_matches("张老师", "张小帅"), "三个字错两个字就不认");
        assert!(title_matches("2026线性代数通知群", "2026线性代数通知梓"), "长名字里错一个字也认");
        assert!(!title_matches("张老师", "王医生"), "没有公共字不认");
        assert!(!title_matches("张老师", "李教授"), "只共享一个字不认");
        assert!(!title_matches("张老师", "我的老师张伟"), "只是多了同样的字也不算（两个方向取小的那个）");
        assert!(title_matches("张老师", "张老师 2"), "同名陌生人加编号：多一个字 → 靠预览时人工核对标题兜底");
        assert!(!title_matches("张老师", ""), "读不到标题一律不认");
        assert!(!title_matches("", "张老师"), "没填名字不认");
    }

    #[test]
    fn text_appears_tolerates_ocr_spacing() {
        assert!(text_appears("明天下午三点开会", "张老师  明天下午三点开会"));
        assert!(text_appears("hello world", "HELLO WORLD\n好"));
        assert!(!text_appears("明天下午三点开会", "今天上午九点集合"));
    }

    #[test]
    fn first_line_skips_blank_lines() {        assert_eq!(first_line("\n\n 复旦信息办 \n第二行"), "复旦信息办");
        assert_eq!(first_line(""), "");
    }

    /// 真窗口冒烟：读得到标题和消息区（默认跳过；**只搜索并打开会话，不发送任何消息**）
    /// `cargo test wechat::tests::real_window_has_title_and_messages -- --ignored --test-threads=1 --nocapture`
    #[test]
    #[ignore = "要开微信并装好中文 OCR；会切换微信里当前打开的会话"]
    fn real_window_has_title_and_messages() {
        if !available() {
            println!("这台机器没有 PowerShell，跳过");
            return;
        }
        restore_window_if_hidden();
        match capture_parts() {
            Ok(shot) => {
                let title = first_line(&shot.title);
                println!("标题：[{title}]；消息区 {} 行；下半屏 {} 行；错误：{:?}",
                    shot.msg.lines().count(), shot.bottom.lines().count(), shot.error);
                assert!(shot.error.is_none(), "截图/OCR 报错：{:?}", shot.error);
                assert!(!title.is_empty(), "标题框没 OCR 出字");
                assert!(!shot.msg.trim().is_empty(), "消息区没 OCR 出字");
            }
            Err(exc) => panic!("截图没跑起来：{exc}"),
        }
    }

    /// 真窗口预览（默认跳过）：Ctrl+F 搜索 → 打开会话 → OCR 标题，**不发消息**
    /// `cargo test wechat::tests::real_preview_opens_chat -- --ignored --test-threads=1 --nocapture`
    #[test]
    #[ignore = "要开微信；会切换微信里当前打开的会话（但绝不发送）"]
    fn real_preview_opens_chat() {
        if !available() {
            println!("这台机器没有 PowerShell，跳过");
            return;
        }
        let name = std::env::var("DANLUME_WECHAT_TEST_NAME").unwrap_or_else(|_| "文件传输助手".to_string());
        let result = preview(&name);
        println!("预览「{name}」：ok={} step={} 标题=[{}] {}", result.ok, result.step, result.title, result.detail);
        // 2026-12-12 在这台机器上实测：Agent 的后台进程收不到模拟输入（连不了交互桌面），
        // 键盘/鼠标事件到不了微信 → 搜不到会话，预览停在标题核对。用「按窗口消息投递」
        // （PostMessage WM_KEYDOWN / WM_CHAR + WM_LBUTTONDOWN）试试不依赖输入焦点的路。
        if result.step == "title" && std::env::var("DANLUME_WECHAT_POSTMSG").is_ok() {
            let text = std::env::var("DANLUME_WECHAT_TEST_TEXT").unwrap_or_else(|_| "测试".to_string());
            match post_message_send(&text) {
                Ok(detail) => println!("PostMessage 投递，窗口已在前台：{detail}"),
                Err(exc) => println!("PostMessage 投递失败：{exc}"),
            }
        }
        assert_eq!(result.step, "preview", "预览没走到标题核对：{}", result.detail);
    }

    #[test]
    fn part_paths_point_at_three_crops() {
        let png = std::path::Path::new("danlume-wechat-shot-1.png");
        let txt = std::path::Path::new("danlume-wechat-text-1.txt");
        let parts = part_paths(png, txt);
        assert!(parts.contains(&PathBuf::from("danlume-wechat-shot-1-msg.png")));
        assert!(parts.contains(&PathBuf::from("danlume-wechat-text-1-title.txt")));
        assert!(parts.contains(&PathBuf::from("danlume-wechat-text-1-bottom.txt")));
        assert_eq!(parts.len(), 8);
    }
}
