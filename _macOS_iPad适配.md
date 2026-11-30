# macOS / iPad 适配（2026-11-30）

> 本文件记录这一轮把 `DanLume-v2`（Tauri 2 + Vue 3 + Rust 桌面端）适配到 macOS 与 iPad 的改动。
> 用户要求「全量代码所有功能都迁移」，本轮把**代码层**全部做完并验证了 Windows 侧不回归；
> macOS / iPad 的**真机编译与手点验收**需要 Mac + Xcode，本机（Windows）做不了，标注为「代码级判断」。

## 1. 结论（先看这个）

| 平台 | 状态 | 依据 |
| --- | --- | --- |
| Windows | ✅ 已验证 | `cargo test` **258 passed / 0 failed / 39 ignored**；`npm run build` **零错误** |
| macOS | 🟡 代码级判断 | Rust 已跨平台、`tauri.conf.json` 已配好 `dmg`/`app`；缺 icns 图标 + 真机编译 |
| iPad (iOS) | 🟡 代码级判断 | 桌面专属能力已 `#[cfg(desktop)]` 门控、iOS 配置已加；缺图标 + Xcode 编译 + 触屏 UI 精修 |

**核心结论**：Rust 后端本来就已经按 `#[cfg(windows)]` / `#[cfg(not(windows))]` 分好了大半，
这一轮把剩下几处**只认 Windows 的路径 / 打开外部程序 / 目录探测**改成跨平台，
再把**只能在桌面端跑的模块**（内嵌子 Webview、多窗口、托盘）用 `#[cfg(desktop)]` 门控，
这样 iOS 目标也能编译。改完 Windows 单测 258 项全绿，说明门控没伤到桌面端。

## 2. 改了哪些文件

### Rust（`src-tauri/src/`）

| 文件 | 改动 |
| --- | --- |
| `paths.rs` | 数据目录跨平台：macOS 用 `~/Library/Application Support/DanLume`，iOS 用 `~/Documents/DanLume`，Linux 用 `$XDG_DATA_HOME`；Windows 行为不变 |
| `webui.rs` | `open_url`：macOS 用 `open`，iOS 返回明确提示，Linux 仍 `xdg-open`，Windows 仍 ShellExecuteW |
| `docs.rs` | `open_with_system`：同上，macOS 用 `open` |
| `endnote.rs` | 新增 macOS 端 `.app` 检测（`/Applications`、`~/Applications`）；`open_with` 在 macOS 用 `open -a` |
| `lib.rs` | ① `mod embed` 加 `#[cfg(desktop)]`；② 内嵌网页/多窗口/托盘相关命令加 `#[cfg(desktop)]` 并在文末补 `#[cfg(mobile)]` 占位命令；③ 托盘 + 关窗缩托盘块加 `#[cfg(desktop)]`；④ `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 加 `#[cfg(windows)]` |

### 配置 / 前端

| 文件 | 改动 |
| --- | --- |
| `src-tauri/tauri.conf.json` | `bundle.targets` 加 `dmg`/`app`；新增 `macOS.minimumSystemVersion=10.15`、`iOS.minimumSystemVersion=13.0` |
| `src/lib/platform.ts` | 新增：前端平台探测（`isMac` / `isIOS` / `isIPad` / `isTouch` / `isDesktop` / `modKey`） |
| `src/App.vue` | `.shell` 加 `is-touch` / `is-ipad` class；触屏加安全区（`env(safe-area-inset-*)`）避让 |
| `src/layout/TitleBar.vue` | 触屏设备隐藏「最小化/最大化/关闭」三个窗口按钮（iPad 没有窗口 chrome） |

## 3. 已验证 vs 代码级判断（不粉饰）

**已验证（本机 Windows）**：
- `cargo test -- --test-threads=1` → **258 passed / 0 failed / 39 ignored**（门控没伤桌面端；`desktop` cfg 在 Windows 上为真，门控代码照常编译）。
- `npm run build`（vue-tsc + vite）→ **零错误**。

**代码级判断（无法在本机验证，需 Mac + Xcode）**：
- macOS / iOS 目标能否**编译**：判断能（下面第 5 节列了全部桌面专属 API 都已门控），但没在 Mac 上跑过 `cargo check --target`。
- macOS 打包（`dmg`/`app`）与 iPad 真机运行：未跑过。
- 密码存储：非 Windows 现在仍是 `plain:` 明文存本机 SQLite（`secrets.rs` 原有的降级）。macOS 上更稳妥的做法是接 Keychain，本轮**没做**（要加依赖 + 签名 entitlement，留作后续）。

## 4. macOS 构建步骤（在 Mac 上）

```bash
# 前置：Xcode + Command Line Tools、Node 20、Rust（rustup）
# 1) 生成 macOS 图标（需要一张 1024×1024 的源 PNG；现有 icons/icon.png 是 512，最好换高清源）
cd DanLume-v2
npm install
npx tauri icon path/to/1024-source.png   # 生成 icons/icon.icns、icons/icon.png 等
# 2) 把 icon.icns 加进 bundle.icon 列表（tauri.conf.json 的 "icon" 数组）
# 3) 构建（出 .app + .dmg）
npm run tauri build
# 产物：src-tauri/target/release/bundle/macos/DanLume.app 与 .dmg
```

开发调试：`npm run tauri dev`。

## 5. iPad（iOS）构建步骤（在 Mac 上）

```bash
cd DanLume-v2
npm install
# 1) 生成 iOS 图标（同样需要 1024 源 PNG）
npx tauri icon path/to/1024-source.png
# 2) 初始化 iOS 工程（生成 src-tauri/gen/apple/ 的 Xcode 工程）
npx tauri ios init
# 3) 用 Xcode 打开，或在命令行直接构建
npx tauri ios build
# 真机：在 Xcode 里选你的 Apple ID 签名（development_team），连 iPad 点 Run
```

iPad 上跑起来后：主界面是同一套 Vue，靠「中栏 / 右栏」切换按钮控制三栏显隐；触屏下窗口按钮已隐藏。**触屏 UI 精修（抽屉导航、大按钮、手势）是后续工作，见第 7 节。**

## 6. 桌面专属能力清单（iPad 上不可用，已门控或前端隐藏）

这些能力依赖桌面专属 Tauri API（内嵌子 Webview `add_child`、多窗口 `WebviewWindowBuilder`、托盘），在 iOS 上**没有对应实现**，移动端调用会返回「只在桌面端可用」：

- 内嵌网页多标签浏览（eHall / eLearning / 图书馆数据库，`embed_*` 命令）；
- eHall 实时抓取（`open_grab` / `ehall_home_open` / `ehall_open`）；
- 空教室网页抓取（`classroom_query` / `classroom_scrape`）；
- 看板娘「梅子」桌面悬浮窗（`mascot_open`，独立置顶窗口）；
- 统一身份认证独立登录窗（`open_uis_window`）；
- 系统托盘、关窗缩托盘；
- 读微信消息（PowerShell + 系统 OCR，本来就只有 Windows 有）。

这些功能在桌面端**完全不受影响**（`#[cfg(desktop)]` 在 Windows/macOS 上为真）。

## 7. 还差什么（按优先级）

1. **Mac 上真机编译一遍**：`cargo check --target aarch64-apple-darwin`（或 x86_64）看 iOS 门控有没有漏网之鱼；我按 Tauri 2.12 源码核过 `add_child` / `WebviewWindowBuilder` / `tray` 都是 `#[cfg(desktop)]`，但没真编译。
2. **图标**：生成 icns + iOS 图标集（第 4、5 节）。
3. **macOS Keychain 存密码**：替换 `secrets.rs` 非 Windows 的 `plain:` 降级（要 entitlement）。
4. **iPad 触屏 UI 精修**：三栏在 iPad 竖屏很挤（默认 208px 侧栏 + 右栏），建议做抽屉导航 + 右栏滑出、加大触控目标、安全区细节；这是「能用 → 好用」的一步，需要真机看着调。
5. **桌面专属入口在 iPad 上隐藏**：`platform.ts` 已就位，可把侧栏里的 eHall/空教室/文档/公式等桌面专属页在触屏下收起（本轮只做了标题栏窗口按钮 + 安全区）。

## 8. 注意

- `secrets.rs` 的 `protect/unprotect` 本来就有 `#[cfg(not(windows))]` 分支，返回 `plain:` 前缀；这一轮**没改它**，避免动到账号 token / SMTP 密码这条线。
- `tauri.conf.json` 里 `bundle.targets` 加了 `dmg`/`app`，在 Windows 上 `tauri build` 会跳过它们（只出 nsis），不影响现有打包。
- 所有 `.bak-20261130` / `.bak-20261122` 文件是历史备份，**没动**。
