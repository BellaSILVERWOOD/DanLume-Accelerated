# macOS / iPad 适配（2026-11-30）

> 本文件记录这一轮把 `DanLume-v2`（Tauri 2 + Vue 3 + Rust 桌面端）适配到 macOS 与 iPad 的改动。
> 用户要求「全量代码所有功能都迁移」，本轮把**代码层**全部做完并验证了 Windows 侧不回归；
> macOS / iPad 的**真机编译与手点验收**需要 Mac + Xcode，本机（Windows）做不了，标注为「代码级判断」。

## 1. 结论（先看这个）

| 平台 | 状态 | 依据 |
| --- | --- | --- |
| Windows | ✅ 已验证 | `cargo test` **258 passed / 0 failed / 39 ignored**（这一轮改动后首跑）；`npm run build` **零错误** |
| macOS | 🟡 代码级判断 | Rust 已跨平台、`tauri.conf.json` 已配好 `dmg`/`app` + `icon.icns`；缺真机编译 |
| iPad (iOS) | 🟡 代码级判断 | 桌面专属能力已 `#[cfg(desktop)]` 门控、抽屉导航 + 右栏浮层 + 安全区已做；缺真机验收 |
| iPhone (iOS) | 🟡 代码级判断 | 与 iPad 同一 iOS 目标；底部标签栏 + 手机布局 + **iOS 18 风格皮肤**已做；缺真机验收 |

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
| `src-tauri/tauri.conf.json` | `bundle.targets` 加 `dmg`/`app`；新增 `macOS.minimumSystemVersion=10.15`、`iOS.minimumSystemVersion=13.0`；图标列表加 `icon.icns` |
| `src-tauri/icons/icon.icns` | **新生成**（从 512 图标升采样，含 icp4/icp5/ic07/ic08/ic09/ic10 六档） |
| `src-tauri/icons/icon-1024.png` | **新生成**（1024 源，供 `npx tauri icon` 再精修） |
| `src/lib/platform.ts` | 新增：前端平台探测（`isMac` / `isIOS` / `isIPad` / `isTouch` / `isDesktop` / `modKey`） |
| `src/App.vue` | `.shell` 加 `is-touch` / `is-ipad` / `nav-open` class；触屏安全区；**触屏响应式**：侧栏变抽屉、右栏变浮层 |
| `src/layout/TitleBar.vue` | 触屏隐藏窗口按钮；加 ☰ 抽屉开关 |
| `src/layout/SideNav.vue` | 触屏隐藏 eHall / 空教室 / 梅子三个桌面专属入口；`PageKey` 类型移到 `lib/appBus.ts` 共享 |
| `src/layout/BottomBar.vue` | **新增**：iPhone 底部标签栏（首页 / 日历 / 作业 / 梅子 / 设置 / 更多） |
| `src/lib/appBus.ts` | 新增共享的 `PageKey` / `NavItem` 类型 |
| `src/lib/platform.ts` | 修正 `isMac` / `isIPad` / 新增 `isIPhone` / `isPhone`（区分 iPhone 与 iPad，修掉 iPhone UA 含 `like Mac OS X` 被误判成 Mac 的问题） |
| `index.html` | viewport 加 `viewport-fit=cover`（刘海屏安全区） |
| `src/App.vue` | 手机竖排布局；`is-phone` class；底部标签栏挂载 |
| `src/layout/TitleBar.vue` | 手机上隐藏 slogan 与「中栏/右栏」chip |
| `src/styles/ios.css` | **新增**：整套 iOS 18 风格皮肤（只在 `html[data-platform="ios"]` 生效）——Liquid Glass 导航栏/标签栏/抽屉、大标题、分组列表（白底 10–12px 圆角、无外阴影）、iOS 系统色（浅 #F2F2F7 / 深 #000 + #1C1C1E）、SF Pro / PingFang 字体、44px 输入框、分段控件（API 服务 / WebUI 对话 / 系统提示词 与 日程 / AI / 文献 两套）、按下回弹反馈、细滚动条、日历单列月历；桌面端完全不挂这个属性，观感不变 |
| `src/main.ts` | `isIOS` 时在 `<html>` 上挂 `data-platform="ios"`，作为 ios.css 的总开关 |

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
2. **iOS 图标集**：已生成 macOS 的 `icon.icns`；iOS 的 AppIcon 资源目录仍建议在 Mac 上 `npx tauri icon` 从 1024 源生成（`tauri ios init` 会带模板）。
3. **macOS Keychain 存密码**：替换 `secrets.rs` 非 Windows 的 `plain:` 降级（要 entitlement）。
4. **iPad 触屏精修（已打底，待真机调）**：抽屉导航 + 右栏浮层 + 安全区已做好（`npm run build` 通过，但没在真机看效果）；页面级的大按钮、手势、竖屏细节还要真机过一遍。
5. **桌面专属页在 iPad 上的剩余隐藏**：eHall / 空教室 / 梅子已藏；文档、公式、作业这些「部分桌面功能」页面仍可见（PDF 阅读 / 公式转换在 App 内能跑，但「用外部程序打开 / xelatex 编译」在 iPad 上不可用，需要时再在页面里分级隐藏）。

## 8. 注意

- `secrets.rs` 的 `protect/unprotect` 本来就有 `#[cfg(not(windows))]` 分支，返回 `plain:` 前缀；这一轮**没改它**，避免动到账号 token / SMTP 密码这条线。
- `tauri.conf.json` 里 `bundle.targets` 加了 `dmg`/`app`，在 Windows 上 `tauri build` 会跳过它们（只出 nsis），不影响现有打包。
- 所有 `.bak-20261130` / `.bak-20261122` 文件是历史备份，**没动**。

## 9. 怎么在 Windows 上预览 iPhone 视图（已验证可行）

Windows 上没有 iOS 模拟器（Xcode 的模拟器只在 mac）。但界面是普通 Web，可以在 Windows 上做**真正的 iPhone 设备模拟**：

1. `npm run dev`（端口 5273）；
2. 用 Chrome 的 DevTools 协议（`--remote-debugging-port=9333` 启动一个 Chrome）：
   - `Emulation.setDeviceMetricsOverride`：390×844、`deviceScaleFactor:2`、`mobile:true`
   - `Emulation.setTouchEmulationEnabled`：`maxTouchPoints:5`
   - `Emulation.setUserAgentOverride`：iPhone UA
3. 这三个是浏览器内核级的模拟，`navigator.maxTouchPoints`、UA、`innerWidth` 都会真的变；
   `platform.ts` 据此判 `isPhone` / `isTouch`，`main.ts` 挂 `data-platform="ios"`，iOS 皮肤才会加载。

⚠️ **别在 Claude 的 Browser pane 里试**：那是 Electron 自己的 webview，UA 和触摸点是宿主进程的，
JS 里 `defineProperty(navigator,...)` 覆盖不了它读到的值，截出来的只是「桌面布局缩到 375px」。

截图目录：`_iphone_shots_ios/`（01 仪表板 / 02 日历 / 03 抽屉 / 04 AI / 05 横屏 / 99 桌面对照）。
其中 `99-desktop-unchanged.png` 是 1440×900 的桌面视图，证明 iOS 皮肤**只在手机上生效、桌面观感完全没变**。
