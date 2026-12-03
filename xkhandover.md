# xkhandover.md · 选课功能交接（给 GPT / Codex）

> 写于 2026-12-03。工作区根目录：`E:\FIles\Lena‘s Files\Study\大学\AgentGeneral`（**不是 git 仓库**，没有 commit/branch/PR）。
> 接手前先读：`AGENTS.md`（铁律，最高优先级）→ `CLAUDE.md` → `_工作日志.md` 末尾 2026-12-01/02 两段。
> 本文件只讲「选课」这一块；其余模块按 CLAUDE.md 的阅读顺序看。

## 1. 这是什么

复旦学生桌面端 DanLume（Tauri 2 + Vue 3 + TS + Rust，`DanLume-v2/`；账号服务端 FastAPI + SQLite，`DanLume-server/`）。
2026-12-01 新加「选课」模块：实时抓复旦教务全量班次 → 按学生画像判「能不能选」→ 手动/自动排无冲突课表 → 导入日历；
AI 面板有 3 个只读工具；只有复旦账号（服务端下发 `course_selection` 能力）可见。

设计 / 计划（已批准并实施完）：
- spec：`DanLume-v2/docs/superpowers/specs/2026-12-01-course-selection-design.md`
- plan：`DanLume-v2/docs/superpowers/plans/2026-12-01-course-selection.md`（12 个任务，已全部执行）

## 2. 当前状态（已验证 vs 代码级判断）

**已验证（2026-12-01 实跑）**
- `npm run build`：零错误。
- `cargo test -- --test-threads=1`：**317 passed / 0 failed / 40 ignored**。
- `DanLume-server/.venv/Scripts/python.exe -m pytest -q`：**110 passed**。
- 服务端已部署到线上 `https://43.108.99.38.sslip.io`（2026-12-02，会话「选课：部署服务端 school+capabilities」）：先备份库与代码、重启后 health 200 持续 6 小时以上；`accounts` 有 `school` 列，9 个复旦账号 `school='fudan'`，settings 有 `migration_school_backfilled=1`、`schools_official=fudan`。
- 回滚命令与备份路径见 `_工作日志.md` 2026-12-02 段。

**代码级判断（没有实跑）**
- 真实 lesson-search 接口（`fdjwgl.fudan.edu.cn/.../lesson-search/...`）**一次都没抓过**。解析器按调研手册的字段名写、多键名容错；没有真实样本。
- 线上 `/me`、`/entitlement` 的 `capabilities` **没有用一个复旦账号实测过**（部署会话手里没有账号口令）。只核对了代码逻辑 + 库里的 school 数据。
- **现在不在选课时段**：529 的全量班次数据可能要开选课才有；即使接口有回应，本期也不做逐班次核对。

**已知风险（部署会话主动说明）**
- 那次是「整包同步」：把本地 `app/` 下 16 个 `.py` 和 `static/admin.html` 全推上去，线上从 11-15 的版本一次性带上了 12-01 的其他改动（学生认证、`reviewer` 角色、`.edu.cn` 准入等）。范围比原计划大，已线上验证健康，但其他功能的回归要留意。

## 3. 接手后第一件事

用任一复旦账号在客户端登录 → 看左侧导航有没有「选课」、打开后能否读到数据。
若「选课」不出现：先在设置里退出再登录一次（让登录响应里的 `capabilities` 写进本机），或检查 `/me` 返回里有没有 `"capabilities": ["course_selection"]`。

## 4. 代码地图

### 客户端 Rust（`DanLume-v2/src-tauri/src/`）
| 文件 | 内容 |
| --- | --- |
| `course_selection.rs`（新，约 2000 行含单测） | 纯逻辑 + 命令层。分层见下 |
| `ai_tools.rs` | `COURSE_TOOLS` 常量；catalog 加 3 个 spec；`definitions()` 按能力过滤；`dispatch_inner` 三个分支 + `course_gate` |
| `account.rs` | `remember_identity()`（读写 `server_school` / `server_capabilities`）、`me()`、`refresh_identity()`（联网确认，403 清能力）、`state()` |
| `commerce.rs` | `capability_list()` / `has_capability()`（没登录一律没有） |
| `timetable_remote.rs` | 新增 `LESSON_SEARCH`、`LESSON_SEARCH_API` 常量；导入日历复用 `import_slots` / `resolve_term_start` / `default_unit_times` |
| `lib.rs` | `mod course_selection;`；命令薄壳 `course_capability / course_fetch / course_catalog / course_check / course_conflicts / course_plan / course_import / account_refresh_identity`，已在 `invoke_handler!` 注册 |

`course_selection.rs` 内部分层：
- 解析：`parse_time_text`（`;` 分块；周次支持 `1~16周`、`1~15(单)周`、`1~5,11~16周`、省略「周」的 `1~5,` 写法；老师取每块最后一个「节」后的名字）
- 选课条件：`parse_sel`（按「适用业务类型」切段，段间或、段内且）→ `check_lesson` / `check_lesson_branch` / `check_lesson_for_route`（本科线/研究生线）
- 冲突：`conflicts` / `block_clash`（同天、节次相交、周次有交集）
- 求解：`solve_plan`（候选少的先排，回溯 + 剪枝，`node_limit` 上限 200000）、`why_no_plan`（逐门理由）
- 快照：`Snapshot`、`snapshot_path`（`<data_dir>/course_snapshots/<学期>.json`，学期号过滤防穿越）、`save_snapshot`（原子写）、`read_snapshot`（先缓存后种子）
- 抓取：`fetch_live`（`uis::visit_with_session(LESSON_SEARCH)` → 同会话 GET `LESSON_SEARCH_API`）、`parse_lesson_search`（多键名容错，HTML 报错）
- 命令实现：`catalog_with / check_with / conflicts_with / plan_with / import_with / fetch_with`（都吃 `Store` + 目录，方便测）

### 选课规则（铁律，别改错）
- **「年级包含」是优先级，不是禁止**；「*不包含」才是硬限制。
- 含类条件遇到画像没填 → `unknown`，结论降为 `maybe`，不判死。
- 用户 2026-12-01 的决定：**只写了「年级包含：2025」的课，2026 级定为能选**（给「可能能选」+ 第一轮不优先提示）。这与 spec §4.3 原文「全段仅年级包含且不命中 → 不能选」冲突，**以用户决定为准**，spec 没改，以代码和本文件为准。
- 业务类型：只有精确的「研究生」归研究生线；「本研融通」归本科线；其他写法归本科线但理由写「未识别」。
- 画像字段：`grade / dept / major / train_type / gender / category(学生类别) / degree_student(是否学历生) / level(学历层次)`，全部是参数。
- 学期号是参数（527 = 2026-2027 第 1 学期，529 = 第 2 学期，530 寒假，528 暑期）；留空时 `resolve_semester` 落课表页嗅探。

### 前端（`DanLume-v2/src/`）
- `pages/CoursePage.vue`（新）：能力门 → 学期/刷新/数据横幅（示例数据 / 旧数据 / 本次刷新失败三态醒目提示）→ 画像表单（存设置 `course_profile`）→ 班次列表（本科/研究生 tab，能选/可能/不能徽标，点开看理由与原始条件）→ 周课表 + 冲突 → 自动排课（已勾课程作为占用）→ 导入日历。
- `components/CourseWeekGrid.vue`（新）：14 节 × 周一~五。
- `api/index.ts`：`Course*` 类型 + `courseCapability/courseFetch/courseCatalog/courseCheck/courseConflicts/coursePlan/courseImport/accountRefreshIdentity`。浏览器预览（非 Tauri）下返回空/失败。
- `lib/appBus.ts`：`PageKey` 加 `"course"`。`layout/SideNav.vue`：NAV 加「选课」，`courseEnabled` prop 控制显隐。`App.vue`：`refreshCourseFlag()` 启动时先读本机能力、再联网 `/me` 确认，窗口重新聚焦再确认；能力没了且停在该页就回仪表板。
- `aiTools.ts`：3 个选课工具（「课程与教务」组）+ 加进 `SLOW_TOOLS`。

### 服务端（`DanLume-server/`）
- `app/db.py`：`accounts.school TEXT NOT NULL DEFAULT ''`；`init_db` 一次性回填（`settings.migration_school_backfilled` 标记，只跑一次）。
- `app/routes_public.py`：注册写 `school`；`_capabilities(settings, school)`（fudan 且在 `schools_official` → `["course_selection"]`，`settings` 非 dict 也安全）；`/me`、登录响应 `account`、`/entitlement` 都带 `school` + `capabilities`。
- `tests/test_course_capability.py`（新）；`deploy/deploy_20261202_app.sh`（这次部署脚本留档）。

## 5. 待办（按优先级）

1. **用一个复旦账号核对 `/me` 与 `/entitlement` 带 `capabilities=["course_selection"]`**，再在客户端确认「选课」出现、页面能读到数据。这是目前唯一「代码对了但没跑过」的环节。
2. **等选课时段开放**：在「选课」页点「刷新」抓一次真实的 529 数据，核对 `count` 与 MATH10027（约 16 个班）、GEND10001（约 18 个班）；抓成 0 条或出现「时间看不懂」时，把真实 JSON 的字段名记下来，补 `parse_lesson_search` 的键名。
3. 观察 12-02 整包部署带来的其他改动（学生认证、reviewer、`.edu.cn` 准入）有无回归。
4. 可选：把个人课表（print-data）当 `busy` 传给求解器；签名/签名按钮 UI 等 spec 之外的小项。

任务细节已在 `_待办清单.md` 第 1 节「选课（2026-12-01）」一行。

## 6. 环境与验证命令

```powershell
# Rust（每次新 shell）
$env:CARGO_HOME="E:\DevTools\rust\cargo"; $env:RUSTUP_HOME="E:\DevTools\rust\rustup"
$env:Path="E:\DevTools\rust\cargo\bin;$env:Path"
cd DanLume-v2; npm run build
cd src-tauri; cargo test -- --test-threads=1      # 期望 317 passed / 0 failed / 40 ignored（2026-12-01 基线）
cd ..\..\DanLume-server; .venv\Scripts\python.exe -m pytest -q   # 期望 110 passed
```
`#[ignore]` 的单测是真数据/联网用例，默认不跑。`course_selection::tests::regen_seed_file` 是用 Rust 解析器重建种子（`resources/course_seed_529.json`）的工具，改了解析器才需要跑。

## 7. 硬规矩（GPT 也照做）

- 源码只用 Edit/Write 改；**不要脚本整段重写大文件**（改前 `cp X X.bak-日期`，脚本写回后断言关键函数还在）。`.ps1` 带中文必须 UTF-8 BOM。
- Rust 测试一律 `--test-threads=1`；碰进程级环境变量的测试用临时目录带进程 id。
- 汇报区分「已验证」与「代码级判断」，不粉饰。
- **动线上服务器 / 发布件 / 论坛帖之前先问用户**；SSH 不连太勤（阿里云风控）。
- GitHub 上传暂停，等用户明确。
- 上下文到 75% 在 `_工作日志.md` 末尾写小结（已完成 / 未完成 / 验证基线 / 下一步），90% 先写小结再压缩。
- 全部中文；术语用「标签页」「目录」；列表左对齐。
