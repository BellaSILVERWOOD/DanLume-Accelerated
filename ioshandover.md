# ioshandover.md · DanLume 的 macOS / iPad / iPhone 适配交接（给 Codex / GPT）

**2026-12-11 更新**

- 安全存储已接入 macOS 与 iOS 的 Security Framework。钥匙串保存随机 AES-256 密钥，SQLite 保存带随机 nonce 的 AES-GCM 密文。启动时以事务迁移旧凭据，钥匙串被锁时保留原记录，下次启动重试。Windows DPAPI 记录留给原设备解密。数据包导出会剥离登记的凭据。
- 用 Windows Rust 工具链分别针对 `aarch64-apple-darwin`、`aarch64-apple-ios` 检查过独立的凭据模块和项目锁定的 IMAP、SMTP、TLS 依赖。测试密钥验证了重复保存、篡改检测和旧 SQLite 迁移。整机运行、系统钥匙串访问、签名和实际邮件 TLS 握手仍须在 Apple 设备验收。
- `src-tauri/icons/ios/` 有 18 张已核对像素尺寸的 RGB 图标，源图沿用现有的 `icon-1024.png`。Mac 首次运行 `npx tauri ios init` 后，将这些 PNG 复制到 `src-tauri/gen/apple/Assets.xcassets/AppIcon.appiconset/`，沿用初始化生成的 `Contents.json`。
- 390px iPhone、820px iPad 的浏览器模拟已检查公式、通知、学生工作、文档、邮箱和文献库，均没有整页横向溢出。窄屏点开邮件后可以返回列表，宽屏 iPad 的邮件和文献详情与列表并排。真机安全区、横屏、WKWebView 和 UIKit 容器仍待验收。

**2026-12-03 更新**　iOS 首批原生迁移采用 UIKit。系统导航、按日查看和普通日程编辑在
`src-tauri/plugins/ios-shell/ios/Sources/`，网页与原生容器的通信在 `src/lib/iosShell.ts`。
登录、完整日历及其余已有页面继续共用主 WebView。下文 12 月 2 日的截图和 CSS 描述属于上一版网页界面。
在 Mac 上首次构建后，按 `docs/superpowers/specs/2026-12-02-ios-native-calendar-design.md` 的验收项测试。

> 写于 2026-12-02。读者是接手这件事的另一个 AI。目标：**把 DanLume 桌面端（Tauri 2 + Vue 3 + Rust）
> 完整地跑到 macOS / iPad / iPhone 上，界面和交互按 Apple 规范来。**
>
> 阅读顺序：本文件 → 工作区根目录 `../AGENTS.md`（铁律）→ 同目录 `_macOS_iPad适配.md`（技术细节）
> → `../_工作日志.md` 末尾两段（2026-12-01 的两条小结）。

---

## 0. 一句话现状

Rust 后端已经跨平台（桌面专属能力全部 `#[cfg(desktop)]` 门控），前端已经有一套**按 Apple HIG 写的
iOS 皮肤**（只对 iOS/iPadOS 生效，桌面观感不变），**Windows 上构建与测试通过**；
但 **macOS / iOS 目标一次都没有在 Mac 上编译过**，这是当前最大的未知量。

| 平台 | 状态 | 证据 |
| --- | --- | --- |
| Windows（桌面） | ✅ 已验证 | `npm run build` 零错误；`cargo check` 通过；`cargo test` **317 passed / 0 failed / 40 ignored**（§6） |
| macOS | 🟡 代码级判断 | 没有 Mac，没跑过 `cargo check --target aarch64-apple-darwin`，也没打包过 |
| iPad（iPadOS） | 🟡 代码级判断 | 同上；界面用 CDP 设备模拟在 Windows 上截图看过 |
| iPhone（iOS） | 🟡 代码级判断 | 同上 |

**不要相信「已完成」这类说法**，本文每一处都标了是「已验证」还是「代码级判断」。

---

## 1. 工作区结构（只列和这件事相关的）

工作区根：`E:\FIles\Lena‘s Files\Study\大学\AgentGeneral`

```
DanLume-v2/                      ← 主战场：Tauri 2 桌面端
  src/                           Vue 3 前端
    styles/ios.css               ★ iOS 皮肤（HIG 版，唯一需要改外观的地方）
    lib/platform.ts              ★ 平台探测（isMac/isIPad/isIPhone/isPhone/isTouch）
    layout/BottomBar.vue         ★ iPhone 底部标签栏
    layout/SideNav.vue           左导航（iPad/iPhone 上是抽屉）
    layout/TitleBar.vue          顶部栏（iOS 上是导航栏；触屏隐藏窗口按钮）
    App.vue                      外壳 + 三栏布局 + 抽屉状态
    pages/*.vue                  各页面（手机排版靠 ios.css 用 #app .shell 提高特异性覆盖）
  src-tauri/
    src/lib.rs                   ★ 有 22 处 `#[cfg(desktop)]`、16 处 `#[cfg(mobile)]`
    src/paths.rs                 ★ 数据目录按平台分流
    src/webui.rs / docs.rs       ★ 打开外部程序：macOS 用 open
    src/endnote.rs               ★ macOS 增加 .app 检测
    tauri.conf.json              ★ bundle.targets 含 dmg/app；macOS 10.15 / iOS 13
    icons/icon.icns              已生成（从 512 图标升采样）
  _iphone_shots_ios/             ★ 手机截图（10–18 号；99 号是桌面对照）
  _macOS_iPad适配.md             ★ 上一轮的详细改动清单与构建步骤
```

注意：这个目录**不是 git 仓库**，没有版本控制可回退，改之前自己备份（`cp X X.bak-日期`）。

---

## 2. 这次适配做了什么（按文件）

### 2.1 Rust：跨平台

| 文件 | 改动 |
| --- | --- |
| `paths.rs` | 指针文件/兜底数据目录按平台：Windows `%LOCALAPPDATA%`；macOS `~/Library/Application Support/DanLume`；iOS `~/Documents/DanLume`；Linux `$XDG_DATA_HOME` |
| `webui.rs` | `open_url`：macOS `open`，iOS 返回「请在应用内打开」；Linux 仍 `xdg-open` |
| `docs.rs` | `open_with_system` 同上；`reveal_in_explorer`：macOS 用 `open -R`（Finder 定位） |
| `endnote.rs` | 新增 macOS 的 `.app` 检测（`/Applications`、`~/Applications`）；macOS 用 `open -a` 打开 |
| `lib.rs` | `mod embed` 等**桌面专属**加 `#[cfg(desktop)]`：内嵌子 Webview（`add_child`）、`WebviewWindowBuilder` 开的所有窗口（eHall 抓取、UIS 登录、看板娘、eHall 首页）、托盘、关窗缩托盘；文件末尾加 **`#[cfg(mobile)]` 占位命令**（同名命令返回「只在桌面端可用」），保证 `generate_handler!` 在 iOS 上也能解析全部命令名 |

**为什么必须门控**：Tauri 2 里 `WebviewWindowBuilder`、`Webview::add_child`、`tauri::tray` 都是
`#[cfg(desktop)]` 的（已在 `tauri-2.12.5` 源码里核对过），iOS 目标直接引用会编译失败。
`get_webview_window` / `emit_to` / `cookie` 是跨平台的，不用门控。

### 2.2 配置与图标

- `tauri.conf.json`：`bundle.targets` 加了 `dmg`、`app`；`macOS.minimumSystemVersion = "10.15"`；`iOS.minimumSystemVersion = "13.0"`；图标列表加了 `icons/icon.icns`。
- `icons/icon.icns`、`icon-1024.png` 是从原 512×512 的 `icon.png` 用 PIL 升采样生成的（160 KB）。
  **iOS 的 AppIcon 资源目录还没生成**，需要 Mac 上跑 `npx tauri icon`。

### 2.3 前端：平台探测 + 手机布局

- `lib/platform.ts`：
  - `isMac` = UA 含 `Macintosh` **且** 无触摸点（修过一个真 bug：iPhone 的 UA 是
    `… like Mac OS X`，用 `Mac OS X` 匹配会把 iPhone 当成 Mac）
  - `isIPhone` = `/iPhone|iPod/`；`isIPad` = UA 含 `iPad`，或 `Macintosh + maxTouchPoints > 1`（iPadOS 13+ 桌面模式）
  - `isPhone` = `isIPhone`；`isTouch` = `maxTouchPoints > 0`
- `main.ts`：`isIOS` 时给 `<html>` 设 `data-platform="ios"` —— **这是整套 iOS 皮肤的开关**。
- `App.vue`：`.shell` 上挂 `is-touch` / `is-ipad` / `is-phone` / `nav-open`；触屏时
  - 左导航变**抽屉**（标题栏 ☰ 打开、点遮罩关闭、选页面自动关闭）
  - 右栏（AI/日程/文献）变**浮层**，触屏默认关闭
  - iPhone 上再挂 `<BottomBar>`（底部标签栏）
- `BottomBar.vue`：首页 / 日历 / 作业 / 梅子 / 设置 / 更多 —— 只有 iPhone 显示，iPad 和桌面不显示。
- `TitleBar.vue`：触屏隐藏最小化/最大化/关闭；iPhone 隐藏 slogan 与「中栏/右栏」切换。
- `SideNav.vue`：触屏隐藏桌面专属入口（eHall、空教室、选课、看板娘「梅子」）。

### 2.4 `styles/ios.css` —— iOS 皮肤（HIG 版）

**这是外观的全部**。文件里每一段都有 `html[data-platform="ios"]` 前缀，桌面端永远不会命中。

按 Apple HIG（iOS 18 组件）取的数：

| 项 | 取值 |
| --- | --- |
| 触控目标 | ≥ 44pt（导航按钮、列表行、页内按钮） |
| 大标题 | 34px / 700，`letter-spacing: 0.37px` |
| 字号 | Dynamic Type：34 / 17 / 16 / 15 / 13 / 12 / 11 |
| 分组列表 | Inset Grouped：44pt 行、0.5px 分隔线（左边缩进）、35pt 组间距、组标题 13px 大写灰 |
| 分段控件 | 底 `rgba(118,118,128,.12)`，选中白药丸 + `0 3px 8px rgba(0,0,0,.12)` |
| 系统色 | 蓝 `#007AFF`（浅）/`#0A84FF`（深）；红 `#FF3B30`/`#FF453A`；绿 `#34C759`/`#30D158`；灰 `#8E8E93` |
| 背景 | 浅 `#F2F2F7` + 白卡片；深 `#000` + `#1C1C1E` 卡片 |
| 按压 | 只淡到 60%，**不缩放** |

文件内章节编号（改的时候按编号找）：

1. 外壳　2. 导航栏　3. 标签栏　4. 侧滑抽屉　5. 右栏/分段控件　6. 页面内容/卡片/输入框
7. AI 面板　8b. 邮箱　8c. 文献库　8d. 备忘录　8e. 作业　8. 日历　9. 触屏通用

**覆盖页面自己的 scoped 样式时**：Vue 的 scoped 样式会带 `data-v-xxx` 属性，特异性比全局选择器高。
`ios.css` 里用 `html[data-platform="ios"] #app .shell .xxx-scroll > .page > .body` 这类长选择器压过去，
改的时候**别缩短选择器**，否则页面上的样式会重新赢回来（踩过两次）。

---

## 3. 手机上各页面现在长什么样（已截图，未在真机看）

截图：`_iphone_shots_ios/`（与本文同目录），390×844 @3x 模拟（iPhone 15 尺寸）

| 截图 | 页面 | 这一轮改了什么 |
| --- | --- | --- |
| `10-dashboard-light` / `18-dashboard-dark` | 仪表板 | 卡片 = 分组表，浅深色都检查过 |
| `11-calendar` | 日历 | 桌面「左月历 + 右侧栏」→ 手机单列；月历行高 78→52px |
| `12-homework` | 作业 | 顶部操作按钮铺满两行 |
| `13-settings` | 设置 | 232px 左分类栏 → 横向滚动胶囊 |
| `14-drawer` | 抽屉导航 | 补行间分隔线（0.5px，左右各缩进 12px） |
| `15-mail` | 邮箱 | 列表全宽（之前右侧被挤成窄条）；点开邮件**详情全屏覆盖**；收件箱/发件箱为分段控件 |
| `16-lit` | 文献库 | 「在线检索」竖排标题改横排、输入框独占一行；列表全宽；详情覆盖 |
| `17-memos` | 备忘录 | 列表 + 编辑器上下堆叠（编辑器工具条之前竖着排成一列） |
| `99-desktop-unchanged` | 桌面 1440×900 | 证明 iOS 皮肤**不影响桌面** |

---

## 4. 怎么在 Windows 上预览 iPhone 视图（已验证可行）

**Windows 上没有 iOS 模拟器**（Simulator 是 Xcode 组件，只能在 macOS 跑）。但界面是普通 Web，可以在 Windows 上做浏览器内核级设备模拟：

1. `cd DanLume-v2 && npm run dev`（固定端口 5273）；
2. 启动一个可远程调试的 Chrome：
   `chrome.exe --headless=new --remote-debugging-port=9333 --user-data-dir=<临时目录> about:blank`
3. 用 CDP 设置三样：`Emulation.setDeviceMetricsOverride`（390×844、dpr 3、mobile）、
   `Emulation.setTouchEmulationEnabled`（maxTouchPoints 5）、`Emulation.setUserAgentOverride`（iPhone UA），
   然后导航到 `http://localhost:5273/`。
4. 首次使用有注册门，点「先离线使用」进入。

⚠️ **不要用 Claude 桌面端的 Browser pane 预览**：那是 Electron 自己的 webview，JS 里用
`defineProperty` 改 `navigator.userAgent` / `maxTouchPoints` 覆盖不了它读到的值，
截出来只是「桌面布局缩到 390px 宽」——之前就因为这个给用户看过错图。

截图脚本我写了一个又删了（避免污染工作区）。需要重写的话，逻辑就是上面四步 + `Page.captureScreenshot`。

---

## 5. 在 Mac 上要做的（这是下一步的主线）

```bash
cd DanLume-v2
npm install
# 1) 先生成图标（需要一张 1024×1024 的源 PNG；现有 icon-1024.png 是 512 升采样来的，有源图就换掉）
npx tauri icon path/to/1024-source.png
# 2) 先确认 Rust 能跨平台编译（这一步会暴露我门控漏掉的地方）
cd src-tauri
rustup target add aarch64-apple-darwin
cargo check --target aarch64-apple-darwin
# 3) macOS 打包
cd .. && npm run tauri build            # 出 .app + .dmg
# 4) iOS 工程 + iPad / iPhone
npx tauri ios init
npx tauri ios build                     # 或在 Xcode 里选 Apple ID 签名后 Run
```

**最可能出问题的地方**（我按源码核对过但没真编译）：
- 某个我只在 `lib.rs` 顶部加门控、但其它文件也调用了的函数漏了门控；
- `tauri.conf.json` 的 `bundle.targets` 里 `nsis` 在 macOS/iOS 上应被忽略（Tauri 会跳过不匹配的平台），但如果报错，去掉它；
- **iOS 上的邮件 TLS**：`native-tls 0.2.18` 走 `security_framework`，`target_vendor = "apple"` 时能编译，
  但 `imp/security_framework.rs` 里有部分 API 在 iOS 上被标 `deprecated`。
  **优先在 Mac 上 `cargo check --target aarch64-apple-ios` 验证 `imap` / `lettre` 能否通过**；
  若编不过，把 `lettre` 的 `native-tls` 换成 `rustls-tls`，同时 `Cargo.toml` 里 `native-tls` 依赖在 iOS 下可换 rustls。

---

## 6. 验证基线

| 命令 | 结果 | 日期 |
| --- | --- | --- |
| `DanLume-v2` `npm run build` | 零错误（构建产物约 987 KB 主 chunk，有 500KB 提示） | 2026-12-02 |
| `src-tauri` `cargo check` | 通过（42 个 warning，都是原有的未用函数） | 2026-12-01 |
| `src-tauri` `cargo test -- --test-threads=1` | **317 passed / 0 failed / 40 ignored** | 2026-12-02 |
| iPhone 截图 | CDP 模拟，`data-platform=ios`、`maxTouchPoints=5` 已确认 | 2026-12-02 |

> 2026-12-01 曾有两个 `course_selection` 用例失败（另一个会话在改选课功能），12-02 复跑已全绿。

```powershell
# 每次新 shell 先设 Rust 环境
$env:CARGO_HOME="E:\DevTools\rust\cargo"; $env:RUSTUP_HOME="E:\DevTools\rust\rustup"
$env:Path="E:\DevTools\rust\cargo\bin;$env:Path"
cd DanLume-v2\src-tauri; cargo test -- --test-threads=1   # 必须单线程：测试改进程级 LUMINA_DATA_DIR
```

---

## 7. 坑（都真踩过）

1. **`#[cfg(desktop)]` 在 Windows/macOS 上为真，只在 iOS/Android 上为假** —— 加门控后必须在 Windows 上跑一次
   `cargo check` + `cargo test`，确认桌面端没被误伤。
2. **`<script setup>` 里不能写 `export`** —— 共享类型要放到普通 `.ts`（本项目放在 `lib/appBus.ts`）。
3. **scoped 样式特异性高** —— 见 §2.4 末段。
4. **iPhone UA 里有 `like Mac OS X`** —— 判 Mac 要用 `Macintosh` + 触摸点数为 0。
5. **`.shell` 在触屏上是竖排**（标题栏 / 内容 / 底部标签栏）；桌面是弹性三栏，别把两套规则混着写。
6. **这个目录没有 git**，改前备份。
7. **另一个会话也在改这个仓库**（选课 / 班级日程 / 商业化），`store.rs`、`lib.rs`、`account.rs` 的改动时间可能是
   今天但不是我改的。改文件前先看内容，不要按旧记忆覆盖。

---

## 8. 还没做的（按优先级）

1. **在 Mac 上编译**（§5）——最高优先级，可能暴露编译错误。
2. **iOS 图标集**已生成，首次在 Mac 初始化工程后按文首复制，交给 Xcode 验收。
3. **iOS 上的邮件 TLS**：依赖已通过 iOS 目标类型检查，仍要验证最终链接与真机 TLS 握手。
4. **macOS 密码存储**已接钥匙串，仍须实测签名应用的首次访问、重启解密、锁定与解锁。
5. **手机端页面**已补公式、通知、学生工作、文档布局，仍须验证系统文件访问和软键盘。
6. **iPad 分栏**已在宽屏邮件和文献页启用。仍须真机检查系统分屏、横屏和旋转。
7. **安全区 / 横屏**：`env(safe-area-inset-*)` 已接；横屏标签栏已改矮。真机还没看。

---

## 9. 给接手者的第一句话

> 先用 Mac 跑 `cargo check --target aarch64-apple-darwin`，把编译错误逐个修掉；
> 编译通过后 `npx tauri ios build`，用 Xcode 装到 iPad 和 iPhone 上看 `_iphone_shots_ios/`
> 里的界面在真机上是否和截图一致，重点看刘海安全区、横屏、邮件详情覆盖这三处。

---

## 附录：全量 `cargo test` 结果（2026-12-02）

```
test result: ok. 317 passed; 0 failed; 40 ignored; 0 measured; 0 filtered out; finished in 23.34s
```

40 个 ignored 是真数据/联网用例（真实 eLearning 会话、真实微信、真实服务器上报等），默认跳过。
