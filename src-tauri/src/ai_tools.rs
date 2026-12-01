//! AI 工具层：完全对照旧版 `_lumina/lumina/ai_tools.py` 的 41 个工具。
//!
//! 三层：
//! 1. `catalog()`：工具清单（名字 / 中文名 / 说明 / 参数 schema / 风险档 / 默认开关），
//!    与旧版 `_SPECS` 逐条对应；
//! 2. `definitions()`：按 `ai_tools_enabled`（全局）与 `tool_on_<名字>`（单个）过滤后，
//!    给模型看的 OpenAI tools 数组；
//! 3. `dispatch()`：真正执行，返回 `{"ok": bool, "summary": "一句话结果", …}`（与旧版一致）。
use serde_json::{json, Value};

use crate::store::Store;

/// 旧版 `MAX_TOOL_ROUNDS = 6` 已经**不再作为上限**（用户要求每轮对话不限制工具调用）。
/// 这里只留一个极端保护值：正常对话的循环会在「模型不再返回 tool_calls」时自然结束。
pub const MAX_TOOL_ROUNDS: usize = 1000;
/// 全局总开关（与旧版同名）
pub const TOOLS_ENABLED_KEY: &str = "ai_tools_enabled";

/// 选课工具（只读；没有 course_selection 能力时不下发、也不执行）
pub const COURSE_TOOLS: [&str; 3] = ["course_search", "course_check", "course_plan"];

/// 每次执行前都要用户点头的工具（旧版是弹窗确认；v2 由模型先问、带 confirm=true 再执行）
pub const NEEDS_CONFIRM: [&str; 7] = [
    "mail_send",
    "setting_set",
    "zip_extract",
    "fs_write",
    "fs_discard",
    "pdf_download",
    "endnote_export",
];

fn p(kind: &str, desc: &str) -> Value {
    json!({ "type": kind, "description": desc })
}

fn spec(name: &str, label: &str, desc: &str, risk: &str, on: bool,
        props: Value, required: &[&str]) -> Value {
    let mut props = props;
    if NEEDS_CONFIRM.contains(&name) {
        if let Some(map) = props.as_object_mut() {
            map.insert(
                "confirm".to_string(),
                p("boolean", "只有在你已明确同意之后，才置 true 再调用一次"),
            );
        }
    }
    json!({
        "name": name,
        "label": label,
        "description": desc,
        "risk": risk,
        "default": on,
        "parameters": { "type": "object", "properties": props, "required": required },
    })
}

/// 41 个工具的清单（顺序、名字、风险档、默认值与旧版一致）
pub fn catalog() -> Vec<Value> {
    let date = || p("string", "日期，格式 YYYY-MM-DD（例如 2026-10-24）");
    let time = || p("string", "时间，24 小时制 HH:MM（例如 09:30）");
    vec![
        // ---------------- 日程与专注 ----------------
        spec("schedule_list", "查日程",
             "查看某个时间段内的日程（默认从今天起 7 天）。回答「我明天有什么安排」这类问题前先调用它。",
             "low", true,
             json!({
                 "date_from": p("string", "开始日期 YYYY-MM-DD，默认今天"),
                 "date_to": p("string", "结束日期 YYYY-MM-DD（含），默认开始日期 +7 天"),
                 "keyword": p("string", "只看标题/备注里包含这个词的日程，可留空"),
             }), &[]),
        spec("schedule_add", "加日程",
             "在日历里新建一条日程。用户说「明天下午三点开组会」这种就调用它。",
             "low", true,
             json!({
                 "title": p("string", "日程标题"),
                 "date": date(),
                 "start_time": time(),
                 "end_time": time(),
                 "description": p("string", "备注，可留空"),
                 "color": p("string", "颜色：violet/teal/amber/rose/sky，默认 violet"),
                 "remind_minutes": p("integer", "提前多少分钟提醒；0=开始时，不填=不提醒"),
             }), &["title", "date"]),
        spec("schedule_update", "改日程",
             "修改一条已有日程（只传要改的字段）。先用 schedule_list 拿到 id。",
             "low", true,
             json!({
                 "event_id": p("integer", "日程 id（schedule_list 返回的 id）"),
                 "title": p("string", "标题"),
                 "date": date(),
                 "start_time": time(),
                 "end_time": time(),
                 "description": p("string", "备注"),
                 "color": p("string", "颜色：violet/teal/amber/rose/sky"),
                 "remind_minutes": p("integer", "提前多少分钟提醒"),
                 "done": p("boolean", "是否标记为已完成"),
             }), &["event_id"]),
        spec("schedule_delete", "删日程",
             "删除一条日程（用户明确要求删掉时才用）。", "mid", true,
             json!({ "event_id": p("integer", "日程 id") }), &["event_id"]),
        spec("countdown_add", "加倒计时",
             "新建重要日倒计时（考试 / 截止日）。", "low", true,
             json!({
                 "title": p("string", "倒计时标题"),
                 "day": date(),
                 "note": p("string", "备注，可留空"),
             }), &["title", "day"]),
        spec("pomodoro_start", "开始专注",
             "启动应用里的专注计时器。", "low", true,
             json!({
                 "minutes": p("integer", "专注多少分钟，默认 25"),
                 "label": p("string", "这一轮专注做什么，可留空"),
             }), &[]),
        // ---------------- 课程与教务 ----------------
        spec("elearning_courses", "读 eLearning",
             "读取 eLearning（Canvas）里的课程、作业和截止时间。需要之前在「作业」页登录过一次。",
             "low", true,
             json!({ "keyword": p("string", "只看课程名或作业名里包含这个词的，可留空") }), &[]),
        spec("elearning_download", "下载课程文件",
             "把 eLearning 的课程文件与作业附件下载到本机下载目录（重名会跳过）。", "mid", true,
             json!({
                 "keyword": p("string", "只下载课程名包含这个词的文件，可留空=全部"),
                 "limit": p("integer", "最多下载几个文件，默认 40"),
             }), &[]),
        spec("timetable_fetch", "抓课表",
             "把课表写进日历：给 .ics 文件路径就导入（旦夕 / 教务都能导出 .ics，重复的课会跳过）。",
             "mid", true,
             json!({
                 "semester": p("string", "学期编号，一般留空，程序会自己找"),
                 "term_start": p("string", "学期第一周周一 YYYY-MM-DD，留空则按文件里的日期算"),
                 "ics_path": p("string", "导出的 .ics 文件路径（v2 走这条通路）"),
             }), &[]),
        // ---------------- 选课（复旦；只读本地快照，不主动联网） ----------------
        spec("course_search", "查选课班次",
             "查复旦某个学期的全部教学班（课序号、老师、上课时间、已选/上限、考核方式、选课条件）。\
              给 profile 会顺手告诉我这个学生每个班次「能不能选」的判断。数据来自选课页最近一次刷新的本地快照。",
             "low", true,
             json!({
                 "semester": p("string", "学期号（如 529 = 2026-2027 第 2 学期），留空=上次用的"),
                 "keyword": p("string", "课名 / 课程代码 / 课序号里包含的字，可留空"),
                 "teacher": p("string", "只看这位老师，可留空"),
                 "dept": p("string", "只看这个院系，可留空"),
                 "profile": {
                     "type": "object",
                     "description": "学生画像：grade / dept / major / train_type / gender / category / degree_student / level（空串=不知道）",
                 },
                 "limit": p("integer", "最多返回几条，默认 20"),
             }), &[]),
        spec("course_check", "能不能选",
             "判断这个学生能不能选这些班次，逐条给出理由。规则：年级包含是优先级不是禁止；院系/专业/性别等「包含」是硬限制；\
              学生没填的画像项按「可能能选·待核对」处理。",
             "low", true,
             json!({
                 "semester": p("string", "学期号，留空=上次用的"),
                 "profile": {
                     "type": "object",
                     "description": "学生画像：grade / dept / major / train_type / gender / category / degree_student / level",
                 },
                 "codes": p("string", "课序号，逗号分隔（如 MATH10027.14,PHYS10002.03）"),
             }), &["profile", "codes"]),
        spec("course_plan", "排无冲突课表",
             "给定要修的课和学生画像，自动排出几套互不冲突的课表（可要求少早八 / 少空档 / 指定老师）。",
             "low", true,
             json!({
                 "semester": p("string", "学期号，留空=上次用的"),
                 "profile": { "type": "object", "description": "学生画像（同 course_check）" },
                 "wanted": {
                     "type": "array",
                     "description": "要修的课：[{course_code, teacher(可空), required}]",
                     "items": { "type": "object" },
                 },
                 "avoid_morning": p("boolean", "少排第 1–2 节"),
                 "minimize_gaps": p("boolean", "少留空档"),
                 "max_results": p("integer", "最多几个方案，默认 5"),
             }), &["profile", "wanted"]),
        // ---------------- 本地文件 ----------------
        spec("fs_list", "看本地目录",
             "列出本机某个目录里的文件（只能在你允许的目录里）。", "low", true,
             json!({
                 "path": p("string", "目录，留空=下载目录"),
                 "limit": p("integer", "最多列多少项，默认 400"),
             }), &[]),
        spec("fs_read", "读本地文件",
             "读取本机上的文本文件内容（只能读你允许的目录）。", "low", true,
             json!({
                 "path": p("string", "文件路径（必填）"),
                 "limit": p("integer", "最多读多少字节，默认按设置"),
             }), &["path"]),
        spec("fs_search", "搜本地文件",
             "在你允许的目录里，按文件内容搜索关键词，返回命中的文件与上下文片段。",
             "low", true,
             json!({
                 "keyword": p("string", "要找的关键词"),
                 "path": p("string", "从哪个目录开始找，留空=下载目录"),
                 "limit": p("integer", "最多返回几条，默认 50"),
             }), &["keyword"]),
        spec("fs_write", "写本地文件",
             "把文本写入本机文件（只有开了这个工具才可用）。用户明确要求保存/新建文件时才调用。",
             "mid", false,
             json!({
                 "path": p("string", "文件路径（必填）"),
                 "content": p("string", "要写入的文本"),
                 "append": p("boolean", "true=追加到末尾，默认覆盖"),
             }), &["path", "content"]),
        spec("fs_discard", "丢弃文件（改名）",
             "把文件「丢弃」：不会真的删除，而是把文件名改成 `[discarded] 原名`。", "mid", false,
             json!({ "path": p("string", "要丢弃的文件路径（必填）") }), &["path"]),
        // ---------------- Agent 沙箱（只能在自己目录里动手） ----------------
        spec("sandbox_list", "看沙箱",
             "列出 Agent 沙箱目录里的文件。做「整理资料 / 生成文件」这类事之前先看一眼。",
             "low", true,
             json!({ "path": p("string", "相对沙箱的目录，留空=根目录") }), &[]),
        spec("sandbox_read", "读沙箱文件",
             "读沙箱里的一个文本文件（相对路径）。",
             "low", true,
             json!({ "path": p("string", "相对沙箱的文件路径，例如 notes.md") }), &["path"]),
        spec("sandbox_write", "写沙箱文件",
             "在沙箱里写一个文本文件（会建目录、覆盖同名文件）。只能写沙箱里，不能碰磁盘其它地方。",
             "low", true,
             json!({
                 "path": p("string", "相对沙箱的文件路径，例如 out/summary.md"),
                 "content": p("string", "文件内容"),
             }), &["path", "content"]),
        spec("sandbox_run", "沙箱里跑命令",

             "在沙箱目录里执行一条 shell 命令（Windows 上走 cmd /C），输出会截断；默认不限时长，跑到命令自己结束。默认是关的：只有用户本人在面板里打开开关后才会执行，每次调用还会再问用户一次。",
             "high", false,
             json!({ "command": p("string", "要执行的命令，工作目录就是沙箱") }), &["command"]),

        // ---------------- 通讯录（要用户明确授权才给） ----------------
        spec("contacts_search", "查通讯录",
             "按姓名 / 职位 / 邮箱 / 微信备注名 / 手机号在用户的通讯录里找人，返回联系方式。只有用户在 AI 页面打开「允许读取通讯录」后才会出现在这里。",
             "low", true,
             json!({ "keyword": p("string", "姓名或关键词，留空则列前 10 人"),
                     "limit": p("integer", "最多返回几人，默认 10") }), &[]),

        // ---------------- 只读信息 ----------------
        spec("time_now", "看时间", "返回精确日期/时间/星期/时区（只读）。", "low", true, json!({}), &[]),
        spec("sys_info", "看电脑状况",
             "CPU 核数 / 系统版本 / 本机名 / 数据目录 / 数据库大小 / 本机 IP（只读）。",
             "low", true, json!({}), &[]),
        spec("app_state", "看应用状态",
             "今天日程、未读通知、邮件数、备忘数（只读）。", "low", true, json!({}), &[]),
        spec("memo_search", "搜备忘",
             "在本地备忘里搜关键词（只读）。", "low", true,
             json!({
                 "keyword": p("string", "关键词"),
                 "limit": p("integer", "最多返回几条，默认 10"),
             }), &["keyword"]),
        spec("memo_append", "记到备忘",
             "往备忘里追加一段（没有同名就新建），只写应用内数据。", "low", true,
             json!({
                 "title": p("string", "备忘标题"),
                 "text": p("string", "要记的内容（必填）"),
             }), &["text"]),
        spec("usage_stats", "看用量",
             "本机 API 调用次数 / 会话数 / 工具开关状态（只读）。", "low", true, json!({}), &[]),
        spec("tool_help", "查可用工具",
             "列出现在能用哪些工具（只读）。", "low", true, json!({}), &[]),
        spec("window_list", "看窗口标题",
             "列出当前可见窗口标题（暴露你开着什么，默认关）。", "mid", false,
             json!({ "limit": p("integer", "最多列几个，默认 20") }), &[]),
        spec("flashcards_create", "生成复习卡片",
             "把知识点做成复习卡片（存进备忘，默认关）。", "mid", false,
             json!({
                 "cards": p("array", "[{front, back}] 卡片数组"),
                 "source": p("string", "来源说明，可留空"),
             }), &["cards"]),
        // ---------------- 网络与资料 ----------------
        spec("web_search", "上网搜索",
             "通用网页搜索（DuckDuckGo，失败时用 Bing）。", "low", true,
             json!({
                 "query": p("string", "搜索词"),
                 "limit": p("integer", "返回几条，默认 5"),
             }), &["query"]),
        spec("web_fetch", "读网页",
             "抓网页正文转纯文本（限长）。", "low", true,
             json!({
                 "url": p("string", "网页地址"),
                 "limit": p("integer", "最多多少字符，默认 4000"),
             }), &["url"]),
        spec("video_search", "找课程视频",
             "找 B 站 / MOOC 上的课程视频（用网页搜索实现）。", "low", true,
             json!({
                 "query": p("string", "要找的课程名或知识点"),
                 "limit": p("integer", "返回几条，默认 5"),
             }), &["query"]),
        spec("course_resource_search", "找课件资料",
             "找讲义 / 课件 / 习题：先翻本地课程文件，再上网搜。", "low", true,
             json!({
                 "keyword": p("string", "关键词"),
                 "limit": p("integer", "返回几条，默认 5"),
             }), &["keyword"]),
        spec("resource_push", "推送资源",
             "把资源存进「学习资源」备忘里，方便以后找。", "low", true,
             json!({
                 "items": p("array", "[{title, url, note}] 资源数组"),
                 "kind": p("string", "类型：video/pdf/site，可留空"),
             }), &["items"]),
        // ---------------- 文献与引用 ----------------
        spec("arxiv_search", "搜 arXiv", "arXiv 检索（不用 Key）。", "low", true,
             json!({
                 "query": p("string", "检索词"),
                 "limit": p("integer", "返回几条，默认 5"),
                 "project": p("string", "存进哪个项目，可留空"),
             }), &["query"]),
        spec("crossref_search", "搜 Crossref",
             "Crossref 检索（DOI / 期刊 / 出版社）。", "low", true,
             json!({
                 "query": p("string", "检索词"),
                 "limit": p("integer", "返回几条，默认 5"),
                 "project": p("string", "存进哪个项目，可留空"),
             }), &["query"]),
        spec("semantic_scholar_search", "搜 Semantic Scholar",
             "带引用数与摘要的检索。", "low", true,
             json!({
                 "query": p("string", "检索词"),
                 "limit": p("integer", "返回几条，默认 5"),
                 "project": p("string", "存进哪个项目，可留空"),
             }), &["query"]),
        spec("doi_lookup", "按 DOI 查", "DOI 精确查元数据 + BibTeX。", "low", true,
             json!({
                 "doi": p("string", "形如 10.1145/xxxx 的 DOI"),
                 "project": p("string", "存进哪个项目，可留空"),
             }), &["doi"]),
        spec("literature_search", "搜文献",
             "arXiv + Crossref + Semantic Scholar 一起搜并按标题合并去重。", "low", true,
             json!({
                 "query": p("string", "检索词"),
                 "limit": p("integer", "每个源几条，默认 4"),
                 "project": p("string", "存进哪个项目，可留空"),
             }), &["query"]),
        spec("pdf_download", "下载文献 PDF",
             "把 URL 指向的 PDF 下载到「我的文献库」目录（每次都要你确认）。", "mid", true,
             json!({
                 "ids": p("array", "文献 id 数组（旧版参数名，仍兼容）"),
                 "url": p("string", "直接给 PDF 地址（优先）"),
                 "title": p("string", "保存用的文件名，可留空"),
             }), &["ids"]),
        spec("citation_format", "生成引用",
             "GB/T 7714 / APA / BibTeX：按文献 id 从「我的文献库」生成。", "low", true,
             json!({
                 "ids": p("array", "文献 id 数组"),
                 "style": p("string", "gb7714 / apa / bibtex，默认 gb7714"),
             }), &["ids"]),
        spec("endnote_export", "导出给 EndNote",
             "把文献导出成 .enw / .ris 文件。", "low", true,
             json!({
                 "ids": p("array", "文献 id 数组"),
                 "style": p("string", "enw / ris，默认 enw"),
             }), &["ids"]),
        spec("library_open", "打开数据库",
             "给出图书馆 / IEEE / ScienceDirect 的搜索地址（验证交给你）。", "low", true,
             json!({
                 "query": p("string", "检索词"),
                 "which": p("string", "library / ieee / sciencedirect，默认 library"),
             }), &[]),
        // ---------------- 邮件与设置 ----------------
        spec("mail_send", "发邮件",
             "代发邮件（高风险，默认关）：需要你明确给了 to/subject/text 才会发。", "high", false,
             json!({
                 "to": p("string", "收件人邮箱（必填）"),
                 "subject": p("string", "主题"),
                 "text": p("string", "正文纯文本"),
             }), &["to"]),
        spec("setting_get", "读设置",
             "读白名单里允许修改的设置（只读）。", "low", true,
             json!({ "key": p("string", "设置键，留空=列全部白名单键") }), &[]),
        spec("setting_set", "改设置",
             "改白名单设置（高风险，默认关；密码/账号一律不给改）。", "high", false,
             json!({
                 "key": p("string", "设置键（必填）"),
                 "value": p("string", "新值（必填）"),
             }), &["key", "value"]),
        spec("zip_extract", "解压压缩包",
             "解压到指定目录（防路径穿越，默认关）。", "high", false,
             json!({
                 "archive": p("string", "压缩包路径（必填）"),
                 "dest": p("string", "解压到哪，默认同名目录"),
             }), &["archive"]),
    ]
}

fn spec_of(name: &str) -> Option<Value> {
    catalog().into_iter().find(|one| one["name"] == name)
}

fn default_on(name: &str) -> bool {
    spec_of(name)
        .and_then(|one| one.get("default").and_then(|v| v.as_bool()))
        .unwrap_or(true)
}

fn risk_of(name: &str) -> String {
    spec_of(name)
        .and_then(|one| one.get("risk").and_then(|v| v.as_str()).map(String::from))
        .unwrap_or_else(|| "low".to_string())
}

/// 全局总开关（旧版语义：没设过就是开）
pub fn globally_on(store: &Store) -> bool {
    store
        .setting(TOOLS_ENABLED_KEY)
        .map(|text| text.trim() != "0")
        .unwrap_or(true)
}

/// 单个工具的开关（`tool_on_<name>`，没设过取默认值）
pub fn tool_on(store: &Store, name: &str) -> bool {
    match store.setting(&format!("tool_on_{name}")) {
        Some(text) => match text.trim() {
            "1" => true,
            "0" => false,
            _ => default_on(name),
        },
        None => default_on(name),
    }
}

/// 给模型看的 tools 数组（关掉的工具根本不出现在里面，与旧版一致）
pub fn definitions(store: &Store) -> Vec<Value> {
    if !globally_on(store) {
        return Vec::new();
    }
    catalog()
        .into_iter()
        .filter(|one| {
            let name = one["name"].as_str().unwrap_or_default().to_string();
            // 通讯录：用户没在 AI 页面打开「允许读取通讯录」时，这个工具根本不给模型
            if name == "contacts_search" && !crate::student::ai_allowed(store) {
                return false;
            }
            // 选课：只有服务端下发了 course_selection 能力的复旦账号才给这三个工具
            if COURSE_TOOLS.contains(&name.as_str())
                && !crate::commerce::has_capability(store, crate::course_selection::COURSE_SELECTION_CAP)
            {
                return false;
            }
            tool_on(store, &name)
        })
        .map(|one| {
            json!({
                "type": "function",
                "function": {
                    "name": one["name"],
                    "description": one["description"],
                    "parameters": one["parameters"],
                }
            })
        })
        .collect()
}

// ------------------------------------------------------------------ 执行
fn ok(summary: impl Into<String>) -> Value {
    json!({ "ok": true, "summary": summary.into() })
}

fn with_items(summary: impl Into<String>, items: Value) -> Value {
    json!({ "ok": true, "summary": summary.into(), "items": items })
}

fn fail(message: impl Into<String>) -> Value {
    json!({ "ok": false, "summary": message.into() })
}

fn arg_str(args: &Value, key: &str) -> String {
    args.get(key)
        .and_then(|one| one.as_str())
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn arg_i64(args: &Value, key: &str, fallback: i64) -> i64 {
    args.get(key).and_then(|one| one.as_i64()).unwrap_or(fallback)
}

fn arg_bool(args: &Value, key: &str, fallback: bool) -> bool {
    args.get(key).and_then(|one| one.as_bool()).unwrap_or(fallback)
}

fn arg_ids(args: &Value) -> Vec<i64> {
    args.get("ids")
        .and_then(|one| one.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|one| {
                    one.as_i64()
                        .or_else(|| one.as_str().and_then(|text| text.parse().ok()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 需要用户点头才能跑的工具（对齐旧版 `HIGH_RISK_NAMES` + `_ALWAYS_CONFIRM`）
///
/// 以前这里是让**模型自己**带 `confirm=true` 再调一次——模型当然会自己点头，
/// 等于没有审核。现在改成真的问用户（J8-3）。
pub fn confirm_reason(name: &str, _args: &Value) -> Option<String> {
    let reason = match name {
        "mail_send" => "会真的把邮件发出去",
        "setting_set" => "会改你的设置",
        "sandbox_run" => "会在这台电脑上执行命令",
        "zip_extract" => "会解压文件到磁盘上",
        "fs_write" | "fs_discard" => "会动你电脑上的文件",
        "elearning_download" | "pdf_download" => "会联网下载文件并写到磁盘",
        "endnote_export" => "会往磁盘写参考文献文件",
        "resource_push" => "会把资源推送出去",
        _ => return None,
    };
    Some(reason.to_string())
}

/// 执行一个工具（不经过用户审核；给「自己点工具」这类明确操作和单测用）
pub fn dispatch(store: &Store, name: &str, args: &Value) -> Value {
    dispatch_inner(store, name, args, None)
}

/// 执行一个工具，动手前先问用户一句；`allow` 返回 false 就不执行
///
/// AI 对话循环走这条（旧版 `ai_tools.set_confirm_handler` 的位置）。
pub fn dispatch_approved(
    store: &Store,
    name: &str,
    args: &Value,
    allow: &mut dyn FnMut(&str, &Value) -> bool,
) -> Value {
    dispatch_inner(store, name, args, Some(allow))
}

fn dispatch_inner(
    store: &Store,
    name: &str,
    args: &Value,
    allow: Option<&mut dyn FnMut(&str, &Value) -> bool>,
) -> Value {
    if !globally_on(store) {
        return fail("AI 工具被全局关掉了（设置 → AI → 工具审核）");
    }
    if !tool_on(store, name) {
        return fail(format!("工具「{name}」是关着的（设置 → AI → 工具审核）"));
    }
    let args = if args.is_null() { json!({}) } else { args.clone() };
    if let Some(reason) = confirm_reason(name, &args) {
        match allow {
            Some(callback) => {
                if !callback(name, &args) {
                    return json!({
                        "ok": false,
                        "denied": true,
                        "summary": format!("用户没同意「{name}」（{reason}），这次没执行。\
                                            换个办法，或者先跟用户说清楚再问一次"),
                    });
                }
            }
            None => {
                // 没人可问（单测 / 明确点工具）：保留旧约定，要模型自己带 confirm=true
                if NEEDS_CONFIRM.contains(&name) && !arg_bool(&args, "confirm", false) {
                    return json!({
                        "ok": false,
                        "needs_confirm": true,
                        "summary": format!(
                            "「{name}」会真的改动数据 / 发出去，要用户明确同意。\
                             先用一句话问清楚；用户同意后带上 confirm=true 再调用一次"
                        ),
                    });
                }
            }
        }
    }
    let result = match name {
        // ---------- 日程 ----------
        "schedule_list" => schedule_list(store, &args),
        "schedule_add" => schedule_add(store, &args),
        "schedule_update" => schedule_update(store, &args),
        "schedule_delete" => schedule_delete(store, &args),
        "countdown_add" => countdown_add(store, &args),
        "pomodoro_start" => pomodoro_start(store, &args),
        // ---------- 信息 ----------
        "time_now" => time_now(),
        "sys_info" => sys_info(store),
        "app_state" => app_state(store),
        "memo_search" => memo_search(store, &args),
        "memo_append" => memo_append(store, &args),
        "usage_stats" => usage_stats(store),
        "tool_help" => tool_help(store),
        "window_list" => window_list(&args),
        "flashcards_create" => flashcards_create(store, &args),
        // ---------- 本地文件 ----------
        "fs_list" => fs_list(store, &args),
        "fs_read" => fs_read(store, &args),
        "fs_search" => fs_search(store, &args),
        "fs_write" => fs_write(store, &args),
        "fs_discard" => fs_discard(store, &args),
        // ---------- Agent 沙箱 ----------
        "sandbox_list" => sandbox_list(&args),
        "sandbox_read" => sandbox_read(&args),
        "sandbox_write" => sandbox_write(&args),
        "sandbox_run" => sandbox_run(store, &args),
        "contacts_search" => contacts_search(store, &args),
        // ---------- 网络 / 文献 ----------
        "web_search" => crate::ai_tools_net::web_search(&args),
        "web_fetch" => crate::ai_tools_net::web_fetch(&args),
        "video_search" => crate::ai_tools_net::video_search(&args),
        "course_resource_search" => crate::ai_tools_net::course_resource_search(store, &args),
        "resource_push" => crate::ai_tools_net::resource_push(store, &args),
        "arxiv_search" => crate::ai_tools_net::arxiv_search(&args),
        "crossref_search" => crate::ai_tools_net::crossref_search(&args),
        "semantic_scholar_search" => crate::ai_tools_net::semantic_scholar_search(&args),
        "doi_lookup" => crate::ai_tools_net::doi_lookup(&args),
        "literature_search" => crate::ai_tools_net::literature_search(&args),
        "pdf_download" => crate::ai_tools_net::pdf_download(store, &args),
        "citation_format" => crate::ai_tools_net::citation_format(store, &args),
        "endnote_export" => crate::ai_tools_net::endnote_export(store, &args),
        "library_open" => crate::ai_tools_net::library_open(&args),
        // ---------- 邮件 / 设置 / 压缩包 ----------
        "mail_send" => crate::ai_tools_net::mail_send(store, &args),
        "setting_get" => setting_get(store, &args),
        "setting_set" => setting_set(store, &args),
        "zip_extract" => crate::ai_tools_net::zip_extract(&args),
        // ---------- 教务 ----------
        "elearning_courses" => elearning_courses(store, &args),
        "elearning_download" => crate::ai_tools_net::elearning_download(store, &args),
        "timetable_fetch" => timetable_fetch(store, &args),
        // ---------- 选课 ----------
        "course_search" => course_search(store, &args),
        "course_check" => course_check(store, &args),
        "course_plan" => course_plan(store, &args),
        other => fail(format!("没有这个工具：{other}")),
    };
    result
}

// ------------------------------------------------------------------ 日程
fn schedule_list(store: &Store, args: &Value) -> Value {
    let today = crate::today_str();
    let from = {
        let text = arg_str(args, "date_from");
        if text.is_empty() { today.clone() } else { text }
    };
    let to = {
        let text = arg_str(args, "date_to");
        if text.is_empty() {
            let base = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                .unwrap_or_else(|_| chrono::Local::now().date_naive());
            (base + chrono::Duration::days(7)).format("%Y-%m-%d").to_string()
        } else {
            text
        }
    };
    let keyword = arg_str(args, "keyword");
    // 走 events_between：重复日程要按规则展开，AI 才能看到「每周三那节课」的每一次
    let rows: Vec<Value> = match store.events_between(&from, &to) {
        Ok(items) => items
            .into_iter()
            .map(|one| {
                json!({
                    "id": one.id,
                    "title": one.title,
                    "description": one.description,
                    "date": one.date,
                    "start_time": one.start_time,
                    "end_time": one.end_time,
                    "done": one.done,
                    "color": one.color,
                    "repeat": one.repeat,
                    "repeat_of": one.repeat_of,
                })
            })
            .collect(),
        Err(_) => return fail("查询日程失败"),
    };
    let filtered: Vec<Value> = if keyword.is_empty() {
        rows
    } else {
        rows.into_iter()
            .filter(|one| {
                let hay = format!("{} {}", one["title"].as_str().unwrap_or_default(),
                                  one["description"].as_str().unwrap_or_default());
                hay.contains(&keyword)
            })
            .collect()
    };
    with_items(
        format!("{from} ~ {to} 有 {} 条日程", filtered.len()),
        json!(filtered),
    )
}

fn schedule_add(store: &Store, args: &Value) -> Value {
    let title = arg_str(args, "title");
    let date = arg_str(args, "date");
    if title.is_empty() || date.is_empty() {
        return fail("新建日程至少要 title 和 date");
    }
    let start = {
        let text = arg_str(args, "start_time");
        if text.is_empty() { "09:00".to_string() } else { text }
    };
    let end = {
        let text = arg_str(args, "end_time");
        if text.is_empty() {
            chrono::NaiveTime::parse_from_str(&start, "%H:%M")
                .map(|t| (t + chrono::Duration::hours(1)).format("%H:%M").to_string())
                .unwrap_or_else(|_| "10:00".to_string())
        } else {
            text
        }
    };
    let remind = args
        .get("remind_minutes")
        .and_then(|one| one.as_i64());
    let input = crate::store::EventInput {
        title: Some(title.clone()),
        description: Some(arg_str(args, "description")),
        date: Some(date.clone()),
        start_time: Some(start.clone()),
        end_time: Some(end.clone()),
        remind_minutes: remind,
        clear_remind: false,
        color: Some({
            let text = arg_str(args, "color");
            if text.is_empty() { "violet".to_string() } else { text }
        }),
        done: None,
        repeat: None,
    };
    match store.add_event(&input) {
        Ok(id) => ok(format!("已新建日程 #{id}：{title}（{date} {start}–{end}）")),
        Err(err) => fail(format!("新建日程失败：{err}")),
    }
}

fn schedule_update(store: &Store, args: &Value) -> Value {
    let Some(id) = args.get("event_id").and_then(|one| one.as_i64()) else {
        return fail("要传 event_id");
    };
    let current = match store.get_event(id) {
        Ok(Some(row)) => row,
        Ok(None) => return fail(format!("没有 id={id} 的日程")),
        Err(err) => return fail(format!("读日程失败：{err}")),
    };
    let input = crate::store::EventInput {
        title: Some({
            let text = arg_str(args, "title");
            if text.is_empty() { current.title.clone() } else { text }
        }),
        description: Some({
            let text = arg_str(args, "description");
            if text.is_empty() { current.description.clone() } else { text }
        }),
        date: Some({
            let text = arg_str(args, "date");
            if text.is_empty() { current.date.clone() } else { text }
        }),
        start_time: Some({
            let text = arg_str(args, "start_time");
            if text.is_empty() { current.start_time.clone() } else { text }
        }),
        end_time: Some({
            let text = arg_str(args, "end_time");
            if text.is_empty() { current.end_time.clone() } else { text }
        }),
        remind_minutes: args
            .get("remind_minutes")
            .and_then(|one| one.as_i64())
            .or(current.remind_minutes),
        clear_remind: false,
        color: Some({
            let text = arg_str(args, "color");
            if text.is_empty() { current.color.clone() } else { text }
        }),
        done: args.get("done").and_then(|one| one.as_bool()),
        repeat: None,
    };
    match store.update_event(id, &input) {
        Ok(true) => {
            let mut summary = format!(
                "已修改日程 #{id}：{}",
                input.title.clone().unwrap_or_default()
            );
            if let Some(done) = args.get("done").and_then(|one| one.as_bool()) {
                let flag = if done { 1 } else { 0 };
                let conn = store.connection();
                let _ = conn.execute(
                    "UPDATE events SET done = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![flag, crate::now_str(), id],
                );
                summary.push_str(if done { "，已标记完成" } else { "，已标记未完成" });
            }
            ok(summary)
        }
        Ok(false) => fail(format!("没有 id={id} 的日程")),
        Err(err) => fail(format!("修改失败：{err}")),
    }
}

fn schedule_delete(store: &Store, args: &Value) -> Value {
    let Some(id) = args.get("event_id").and_then(|one| one.as_i64()) else {
        return fail("要传 event_id");
    };
    match store.delete_event(id) {
        Ok(true) => ok(format!("已删除日程 #{id}")),
        Ok(false) => fail(format!("没有 id={id} 的日程")),
        Err(err) => fail(format!("删除失败：{err}")),
    }
}

fn countdown_add(store: &Store, args: &Value) -> Value {
    let title = arg_str(args, "title");
    let day = arg_str(args, "day");
    if title.is_empty() || day.is_empty() {
        return fail("要传 title 和 day");
    }
    let conn = store.connection();
    let result = conn.execute(
        "INSERT INTO important_dates(title, date, note, color, kind, created_at)
         VALUES (?1, ?2, ?3, 'rose', 'custom', ?4)",
        rusqlite::params![title, day, arg_str(args, "note"), crate::now_str()],
    );
    match result {
        Ok(_) => {
            let days = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")
                .map(|date| (date - chrono::Local::now().date_naive()).num_days())
                .unwrap_or(0);
            ok(format!("已加倒计时：{title}（{day}，还有 {days} 天）"))
        }
        Err(err) => fail(format!("写倒计时失败：{err}")),
    }
}

fn pomodoro_start(store: &Store, args: &Value) -> Value {
    let minutes = arg_i64(args, "minutes", 25).clamp(1, 180);
    let label = arg_str(args, "label");
    let started = crate::now_str();
    let _ = store.set_setting("pomodoro_minutes", &minutes.to_string());
    let _ = store.set_setting("pomodoro_label", &label);
    let _ = store.set_setting("pomodoro_started_at", &started);
    ok(format!(
        "专注计时已开始：{minutes} 分钟{}{}",
        if label.is_empty() { "" } else { "，内容：" },
        label
    ))
}

// ------------------------------------------------------------------ 信息类
fn time_now() -> Value {
    let now = chrono::Local::now();
    let week = ["一", "二", "三", "四", "五", "六", "日"];
    let weekday = week[now.format("%u").to_string().parse::<usize>().unwrap_or(1) - 1];
    with_items(
        format!("现在是 {}", now.format("%Y-%m-%d %H:%M:%S")),
        json!({
            "date": now.format("%Y-%m-%d").to_string(),
            "time": now.format("%H:%M:%S").to_string(),
            "weekday": format!("星期{weekday}"),
            "timezone": now.format("%:z").to_string(),
        }),
    )
}

fn sys_info(store: &Store) -> Value {
    let _ = store;
    let cores = std::thread::available_parallelism()
        .map(|one| one.get())
        .unwrap_or(0);
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let data_dir = crate::paths::data_dir();
    let db = crate::paths::db_path();
    let db_size = std::fs::metadata(&db).map(|one| one.len()).unwrap_or(0);
    with_items(
        format!("{cores} 核 / {host} / 数据目录 {}", data_dir.display()),
        json!({
            "cpu_cores": cores,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "host": host,
            "user": std::env::var("USERNAME").unwrap_or_default(),
            "data_dir": data_dir.display().to_string(),
            "db_path": db.display().to_string(),
            "db_bytes": db_size,
        }),
    )
}

fn app_state(store: &Store) -> Value {
    let today = crate::today_str();
    let events = store.events_on(&today).map(|rows| rows.len()).unwrap_or(0);
    let unread = store.notice_unread_count();
    let memos = {
        let conn = store.connection();
        conn.query_row("SELECT COUNT(*) FROM memos", [], |row| row.get::<_, i64>(0))
            .unwrap_or(0)
    };
    let mails = {
        let conn = store.connection();
        conn.query_row("SELECT COUNT(*) FROM mails", [], |row| row.get::<_, i64>(0))
            .unwrap_or(0)
    };
    with_items(
        format!("今天 {events} 条日程、{unread} 条未读通知、{mails} 封发件、{memos} 条备忘"),
        json!({ "today": today, "events": events, "unread_notices": unread,
                "mails": mails, "memos": memos }),
    )
}

fn memo_search(store: &Store, args: &Value) -> Value {
    let keyword = arg_str(args, "keyword");
    if keyword.is_empty() {
        return fail("要传 keyword");
    }
    let limit = arg_i64(args, "limit", 10).max(1) as usize;
    let rows = store.memos().unwrap_or_default();
    let mut hits = Vec::new();
    for row in rows {
        let text = format!(
            "{} {}",
            row.get("title").and_then(|one| one.as_str()).unwrap_or_default(),
            row.get("text").and_then(|one| one.as_str()).unwrap_or_default(),
        );
        if let Some(pos) = text.find(&keyword) {
            let start = pos.saturating_sub(30);
            let snippet: String = text.chars().skip(start).take(90).collect();
            hits.push(json!({
                "id": row.get("id"),
                "title": row.get("title"),
                "snippet": snippet,
            }));
            if hits.len() >= limit {
                break;
            }
        }
    }
    with_items(format!("搜到 {} 条备忘", hits.len()), json!(hits))
}

fn memo_append(store: &Store, args: &Value) -> Value {
    let text = arg_str(args, "text");
    if text.is_empty() {
        return fail("要传 text");
    }
    let title = {
        let given = arg_str(args, "title");
        if given.is_empty() {
            format!("AI 记的备忘 {}", chrono::Local::now().format("%m-%d %H:%M"))
        } else {
            given
        }
    };
    let html = format!("<p>{}</p>", text.replace('<', "&lt;").replace('>', "&gt;"));
    match store.add_memo(&title, &html) {
        Ok(id) => ok(format!("已记到备忘 #{id}：{title}")),
        Err(err) => fail(format!("写备忘失败：{err}")),
    }
}

fn usage_stats(store: &Store) -> Value {
    let sessions = {
        let conn = store.connection();
        conn.query_row("SELECT COUNT(*) FROM chat_sessions", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0)
    };
    let on = catalog()
        .iter()
        .filter(|one| {
            let name = one["name"].as_str().unwrap_or_default();
            tool_on(store, name)
        })
        .count();
    with_items(
        format!("历史会话 {sessions} 条，已开启工具 {on} 个"),
        json!({ "sessions": sessions, "tools_on": on, "tools_total": catalog().len() }),
    )
}

/// 工具的中文名（确认框里显示「发邮件」，而不是 `mail_send`）
pub fn label_of(name: &str) -> String {
    catalog()
        .into_iter()
        .find(|one| one["name"].as_str() == Some(name))
        .and_then(|one| one["label"].as_str().map(|text| text.to_string()))
        .unwrap_or_else(|| name.to_string())
}

fn tool_help(store: &Store) -> Value {
    let rows: Vec<Value> = catalog()
        .into_iter()
        .map(|one| {
            let name = one["name"].as_str().unwrap_or_default().to_string();
            json!({
                "name": name,
                "label": one["label"],
                "risk": one["risk"],
                "on": tool_on(store, &name),
            })
        })
        .collect();
    let on = rows.iter().filter(|one| one["on"] == true).count();
    with_items(format!("共 {} 个工具，开着 {on} 个", rows.len()), json!(rows))
}

/// 枚举当前可见窗口的标题（对应旧版 `window_list`；默认关，因为会暴露你开着什么）
fn window_list(args: &Value) -> Value {
    let limit = arg_i64(args, "limit", 20).clamp(1, 100) as usize;
    let titles = collect_window_titles();
    if titles.is_empty() {
        return fail("没枚举到窗口（可能被系统策略拦了）");
    }
    let rows: Vec<Value> = titles
        .into_iter()
        .take(limit)
        .map(|one| json!({ "title": one }))
        .collect();
    with_items(format!("当前有 {} 个可见窗口", rows.len()), json!(rows))
}

/// 前台窗口标题（专注离开检测用；拿不到就返回空串）
#[cfg(windows)]
pub fn foreground_title() -> String {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; (len + 1) as usize];
        let written = GetWindowTextW(hwnd, &mut buffer);
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..written as usize])
    }
}

#[cfg(not(windows))]
pub fn foreground_title() -> String {
    String::new()
}

#[cfg(windows)]
fn collect_window_titles() -> Vec<String> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
    };

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<String>);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut buffer = vec![0u16; (len + 1) as usize];
        let written = GetWindowTextW(hwnd, &mut buffer);
        if written > 0 {
            let title = String::from_utf16_lossy(&buffer[..written as usize]);
            let title = title.trim().to_string();
            if !title.is_empty() && !out.contains(&title) {
                out.push(title);
            }
        }
        BOOL(1)
    }

    let mut titles: Vec<String> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM(&mut titles as *mut Vec<String> as isize));
    }
    titles
}

#[cfg(not(windows))]
fn collect_window_titles() -> Vec<String> {
    Vec::new()
}

fn flashcards_create(store: &Store, args: &Value) -> Value {
    let cards = args
        .get("cards")
        .and_then(|one| one.as_array())
        .cloned()
        .unwrap_or_default();
    if cards.is_empty() {
        return fail("要传 cards（[{front, back}]）");
    }
    let mut html = String::new();
    for (index, card) in cards.iter().enumerate() {
        html.push_str(&format!(
            "<p><b>{}. {}</b><br>{}</p>",
            index + 1,
            card.get("front").and_then(|one| one.as_str()).unwrap_or(""),
            card.get("back").and_then(|one| one.as_str()).unwrap_or(""),
        ));
    }
    let title = format!(
        "复习卡片（{} 张）{}",
        cards.len(),
        if arg_str(args, "source").is_empty() {
            String::new()
        } else {
            format!(" · {}", arg_str(args, "source"))
        }
    );
    match store.add_memo(&title, &html) {
        Ok(id) => ok(format!("已生成 {} 张复习卡片（备忘 #{id}）", cards.len())),
        Err(err) => fail(format!("写卡片失败：{err}")),
    }
}

// ------------------------------------------------------------------ 本地文件
fn allowed_roots(store: &Store) -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Some(text) = store.setting("dir_downloads") {
        if !text.trim().is_empty() {
            roots.push(std::path::PathBuf::from(text.trim()));
        }
    }
    if let Some(text) = store.setting("dir_workspace") {
        if !text.trim().is_empty() {
            roots.push(std::path::PathBuf::from(text.trim()));
        }
    }
    roots.push(crate::paths::data_dir());
    roots.push(crate::paths::data_dir().join("elearning"));
    roots
}

fn guard_path(store: &Store, path: &str) -> Result<std::path::PathBuf, String> {
    let raw = std::path::PathBuf::from(path);
    let target = if raw.is_absolute() {
        raw
    } else {
        crate::paths::data_dir().join(raw)
    };
    let canonical = target
        .canonicalize()
        .unwrap_or_else(|_| target.clone());
    for root in allowed_roots(store) {
        if let Ok(base) = root.canonicalize() {
            if canonical.starts_with(&base) {
                return Ok(target);
            }
        }
    }
    Err(format!(
        "这个路径不在允许的目录里（下载目录 / 工作区 / 数据目录）：{}",
        canonical.display()
    ))
}

fn fs_list(store: &Store, args: &Value) -> Value {
    let path = {
        let given = arg_str(args, "path");
        if given.is_empty() {
            store
                .setting("dir_downloads")
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| crate::paths::data_dir().display().to_string())
        } else {
            given
        }
    };
    match guard_path(store, &path) {
        Ok(_) => {}
        Err(err) => return fail(err),
    }
    let limit = arg_i64(args, "limit", 400).max(1) as usize;
    match crate::docs::list_dir(&path) {
        Ok(entries) => {
            let rows: Vec<Value> = entries
                .iter()
                .take(limit)
                .map(|one| {
                    json!({
                        "name": one.name,
                        "kind": one.kind,
                        "size": one.size,
                        "is_dir": one.is_dir,
                        "modified": one.modified,
                    })
                })
                .collect();
            with_items(format!("{} 里有 {} 项", path, rows.len()), json!(rows))
        }
        Err(err) => fail(err),
    }
}

fn fs_read(store: &Store, args: &Value) -> Value {
    let path = arg_str(args, "path");
    if path.is_empty() {
        return fail("要传 path");
    }
    if let Err(err) = guard_path(store, &path) {
        return fail(err);
    }
    let limit = arg_i64(args, "limit", 60_000).max(1) as usize;
    match crate::docs::read_text(&path, limit) {
        Ok(text) => with_items(
            format!("读了 {} 个字符", text.chars().count()),
            json!({ "path": path, "text": text }),
        ),
        Err(err) => fail(err),
    }
}

fn fs_search(store: &Store, args: &Value) -> Value {
    let keyword = arg_str(args, "keyword");
    if keyword.is_empty() {
        return fail("要传 keyword");
    }
    let root = {
        let given = arg_str(args, "path");
        if given.is_empty() {
            store
                .setting("dir_downloads")
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| crate::paths::data_dir().display().to_string())
        } else {
            given
        }
    };
    if let Err(err) = guard_path(store, &root) {
        return fail(err);
    }
    let limit = arg_i64(args, "limit", 50).max(1) as usize;
    let mut hits = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(&root)];
    while let Some(dir) = stack.pop() {
        if hits.len() >= limit {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let big = entry.metadata().map(|one| one.len()).unwrap_or(0) > 2_000_000;
            if big {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|one| one.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(
                ext.as_str(),
                "txt" | "md" | "py" | "js" | "ts" | "json" | "rs" | "c" | "cpp" | "h"
                    | "tex" | "csv" | "html" | "htm" | "log" | "toml" | "yaml" | "yml"
            ) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Some(pos) = text.find(&keyword) {
                let start = pos.saturating_sub(40);
                let snippet: String = text.chars().skip(start).take(120).collect();
                hits.push(json!({
                    "path": path.display().to_string(),
                    "snippet": snippet,
                }));
                if hits.len() >= limit {
                    break;
                }
            }
        }
    }
    with_items(format!("在 {root} 里搜到 {} 个文件", hits.len()), json!(hits))
}

fn fs_write(store: &Store, args: &Value) -> Value {
    let path = arg_str(args, "path");
    let content = args
        .get("content")
        .and_then(|one| one.as_str())
        .unwrap_or_default()
        .to_string();
    if path.is_empty() {
        return fail("要传 path");
    }
    if let Err(err) = guard_path(store, &path) {
        return fail(err);
    }
    let append = arg_bool(args, "append", false);
    let result = if append {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(content.as_bytes()))
    } else {
        std::fs::write(&path, content.as_bytes())
    };
    match result {
        Ok(_) => ok(format!(
            "已{} {}（{} 字节）",
            if append { "追加写入" } else { "写入" },
            path,
            content.len()
        )),
        Err(err) => fail(format!("写文件失败：{err}")),
    }
}

fn fs_discard(_store: &Store, args: &Value) -> Value {
    let path = arg_str(args, "path");
    if path.is_empty() {
        return fail("要传 path");
    }
    let source = std::path::PathBuf::from(&path);
    if !source.exists() {
        return fail(format!("文件不存在：{path}"));
    }
    let name = source
        .file_name()
        .map(|one| one.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let target = source.with_file_name(format!("[discarded] {name}"));
    match std::fs::rename(&source, &target) {
        Ok(_) => ok(format!(
            "已丢弃（改名）：{} → {}；想彻底删就去 {} 里删",
            name,
            target.display(),
            source.parent().map(|one| one.display().to_string()).unwrap_or_default()
        )),
        Err(err) => fail(format!("改名失败：{err}")),
    }
}

// ------------------------------------------------------------------ 设置
fn setting_whitelist() -> Vec<&'static str> {
    vec![
        "theme_mode", "theme_accent", "theme_bg", "theme_alpha", "theme_blur",
        "theme_glass", "theme_browser", "ai_model", "ai_temperature", "ai_thinking",
        "ai_max_tokens", "dir_downloads", "dir_workspace", "weather_city",
        "notices_source", "dashboard_refresh_minutes", "remind_enabled",
        "remind_advance_minutes", "quiet_hours", "auto_backup", "language",
        "week_start", "pomodoro_minutes", "pomodoro_label",
    ]
}

fn setting_get(store: &Store, args: &Value) -> Value {
    let key = arg_str(args, "key");
    if key.is_empty() {
        let rows: Vec<Value> = setting_whitelist()
            .iter()
            .map(|one| json!({ "key": one, "value": store.setting(one).unwrap_or_default() }))
            .collect();
        return with_items(format!("白名单共 {} 个设置", rows.len()), json!(rows));
    }
    if !setting_whitelist().contains(&key.as_str()) {
        return fail(format!("「{key}」不在可读白名单里（密码 / 账号一律不给）"));
    }
    with_items(
        format!("{key} = {}", store.setting(&key).unwrap_or_default()),
        json!({ "key": key, "value": store.setting(&key).unwrap_or_default() }),
    )
}

fn setting_set(store: &Store, args: &Value) -> Value {
    let key = arg_str(args, "key");
    let value = arg_str(args, "value");
    if key.is_empty() {
        return fail("要传 key");
    }
    if !setting_whitelist().contains(&key.as_str()) {
        return fail(format!(
            "「{key}」不在可改白名单里（密码 / 账号 / 密钥一律不给改）"
        ));
    }
    match store.set_setting(&key, &value) {
        Ok(_) => ok(format!("已把 {key} 改成「{value}」")),
        Err(err) => fail(format!("改设置失败：{err}")),
    }
}

// ------------------------------------------------------------------ 教务缓存
fn elearning_courses(store: &Store, args: &Value) -> Value {
    let keyword = arg_str(args, "keyword");
    let items = crate::elearn::cached_items(store);
    if items.is_empty() {
        return with_items(
            "还没有 eLearning 缓存：先在「作业」页读取一次课程".to_string(),
            json!([]),
        );
    }
    let rows: Vec<Value> = items
        .into_iter()
        .filter(|one| {
            keyword.is_empty()
                || one
                    .get("course")
                    .and_then(|value| value.as_str())
                    .map(|text| text.contains(&keyword))
                    .unwrap_or(false)
                || one
                    .get("title")
                    .and_then(|value| value.as_str())
                    .map(|text| text.contains(&keyword))
                    .unwrap_or(false)
        })
        .collect();
    // 旧版 elearning_status：记住「上次读到什么」，作业页也读这个键显示状态
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let _ = store.set_setting(
        "elearning_status",
        &format!("{stamp} 读到 {} 条课程作业", rows.len()),
    );
    with_items(format!("读到 {} 个课程作业", rows.len()), json!(rows))
}

/// 课表：v2 走 .ics 导入（旧版还有一条要内嵌浏览器会话的抓取路径，这里没有那个会话）
fn timetable_fetch(store: &Store, args: &Value) -> Value {
    let path = {
        let given = arg_str(args, "ics_path");
        if !given.is_empty() {
            given
        } else {
            crate::paths::data_dir()
                .join("timetable.ics")
                .display()
                .to_string()
        }
    };
    if !std::path::Path::new(&path).exists() {
        return fail(format!(
            "没找到课表文件：{path}。把旦夕 / 教务导出的 .ics 放到这里，或者用 ics_path 指定路径"
        ));
    }
    match crate::ics::sync(store, &path) {
        Ok(report) => ok(report.summary()),
        Err(err) => fail(err),
    }
}

// ------------------------------------------------------------------ 选课（只读）
fn course_gate(store: &Store) -> Option<Value> {
    if crate::commerce::has_capability(store, crate::course_selection::COURSE_SELECTION_CAP) {
        None
    } else {
        Some(fail("选课只对复旦学生开放（服务端没有授权本账号校内能力）"))
    }
}

/// 学期号：参数 > 上次用的 > 为空（由调用方报错）
fn course_semester(store: &Store, args: &Value) -> String {
    let given = arg_str(args, "semester");
    if !given.is_empty() {
        return given;
    }
    store.setting("course_last_semester").unwrap_or_default().trim().to_string()
}

fn course_snapshot(store: &Store, args: &Value) -> Result<crate::course_selection::Snapshot, Value> {
    let semester = course_semester(store, args);
    if semester.is_empty() {
        return Err(fail("还不知道是哪个学期：请先在「选课」页刷新一次，或者在参数里给 semester（例如 529）"));
    }
    match crate::course_selection::read_snapshot(&crate::course_selection::data_dir(), &semester) {
        Some((snap, _kind)) => Ok(snap),
        None => Err(fail(format!(
            "本地还没有 {semester} 学期的班次数据：请先在「选课」页点「刷新」抓一次"
        ))),
    }
}

fn snapshot_note(snap: &crate::course_selection::Snapshot) -> String {
    let stamp = snap.fetched_at.trim();
    if stamp.is_empty() || snap.source == "seed" {
        return "示例数据（还没有真正抓取过）".to_string();
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    if !stamp.starts_with(&today) {
        return format!("数据抓取于 {stamp}，可能已过时（请让用户在选课页刷新）");
    }
    format!("数据抓取于 {stamp}")
}

const DAY_CN: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

fn course_search(store: &Store, args: &Value) -> Value {
    if let Some(denied) = course_gate(store) {
        return denied;
    }
    let snap = match course_snapshot(store, args) {
        Ok(snap) => snap,
        Err(err) => return err,
    };
    let keyword = arg_str(args, "keyword");
    let teacher = arg_str(args, "teacher");
    let dept = arg_str(args, "dept");
    let profile = args.get("profile").map(crate::course_selection::Profile::from_value);
    let limit = args
        .get("limit")
        .and_then(|one| one.as_i64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;
    let hits: Vec<Value> = snap
        .lessons
        .iter()
        .filter(|l| keyword.is_empty() || l.name.contains(&keyword) || l.code.contains(&keyword) || l.course_code.contains(&keyword))
        .filter(|l| teacher.is_empty() || l.teachers.iter().any(|t| t.contains(&teacher)))
        .filter(|l| dept.is_empty() || l.dept.contains(&dept))
        .map(|l| {
            let mut v = json!({
                "code": l.code,
                "name": l.name,
                "credits": l.credits,
                "teachers": l.teachers,
                "dept": l.dept,
                "exam": l.exam,
                "roll": format!("{}/{}", l.std_count.map(|n| n.to_string()).unwrap_or_default(),
                                l.limit_count.map(|n| n.to_string()).unwrap_or_default()),
                "time": l.blocks.iter().map(|b| {
                    let day = DAY_CN.get((b.weekday as usize).saturating_sub(1)).copied().unwrap_or("?");
                    format!("周{day} {}-{}节", b.start_unit, b.end_unit)
                }).collect::<Vec<_>>(),
                "sel": l.sel,
            });
            if let Some(profile) = &profile {
                let verdict = crate::course_selection::check_lesson_for_route(
                    l, profile, crate::course_selection::route_for(l).kind);
                v["level"] = json!(verdict.level);
            }
            v
        })
        .collect();
    let total = hits.len();
    let shown: Vec<Value> = hits.into_iter().take(limit).collect();
    let summary = format!(
        "{} 学期找到 {total} 个班次（显示前 {} 个；{}）",
        snap.semester,
        shown.len(),
        snapshot_note(&snap)
    );
    with_items(summary, json!(shown))
}

fn codes_arg(args: &Value) -> Vec<String> {
    arg_str(args, "codes")
        .split([',', '，', ' ', ';'])
        .map(|one| one.trim().to_string())
        .filter(|one| !one.is_empty())
        .collect()
}

fn course_check(store: &Store, args: &Value) -> Value {
    if let Some(denied) = course_gate(store) {
        return denied;
    }
    let snap = match course_snapshot(store, args) {
        Ok(snap) => snap,
        Err(err) => return err,
    };
    let profile = args
        .get("profile")
        .map(crate::course_selection::Profile::from_value)
        .unwrap_or_default();
    let codes = codes_arg(args);
    if codes.is_empty() {
        return fail("没有给课序号（codes）");
    }
    let out = crate::course_selection::check_with(
        store, &crate::course_selection::data_dir(), &snap.semester, &profile.to_value(), &codes);
    let summary = out["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let level = item["level"].as_str().unwrap_or("");
                    let label = match level { "ok" => "能选", "no" => "不能选", _ => "可能能选" };
                    format!("{}：{label}", item["code"].as_str().unwrap_or(""))
                })
                .collect::<Vec<_>>()
                .join("；")
        })
        .unwrap_or_default();
    with_items(summary, out["items"].clone())
}

fn course_plan(store: &Store, args: &Value) -> Value {
    if let Some(denied) = course_gate(store) {
        return denied;
    }
    let snap = match course_snapshot(store, args) {
        Ok(snap) => snap,
        Err(err) => return err,
    };
    let profile = args.get("profile").cloned().unwrap_or_else(|| json!({}));
    let wanted = args.get("wanted").cloned().unwrap_or_else(|| json!([]));
    let prefs = json!({
        "avoid_morning": args.get("avoid_morning").cloned().unwrap_or(json!(false)),
        "minimize_gaps": args.get("minimize_gaps").cloned().unwrap_or(json!(false)),
        "max_results": args.get("max_results").cloned().unwrap_or(json!(5)),
    });
    let out = crate::course_selection::plan_with(
        store,
        &crate::course_selection::data_dir(),
        &snap.semester,
        &profile,
        &wanted,
        &json!([]),
        &prefs,
    );
    let plans = out["plans"].as_array().cloned().unwrap_or_default();
    if plans.is_empty() {
        let why = out["reasons"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|r| {
                        Some(format!("{}：{}", r["courseCode"].as_str()?, r["reason"].as_str()?))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let hint = if why.is_empty() {
            "必选课没有可选班次，或指定老师和已有时间冲突".to_string()
        } else {
            why.join("；")
        };
        return fail(format!("排不出无冲突的方案。{hint}（{}）", snapshot_note(&snap)));
    }
    let summary = plans
        .iter()
        .enumerate()
        .map(|(index, plan)| {
            let missing = plan["missing"].as_array().map(|m| m.len()).unwrap_or(0);
            format!(
                "方案 {}：{} 冲突 · {} 早八 · {} 空档{}",
                ('A' as u8 + index as u8) as char,
                plan["conflicts"],
                plan["morning"],
                plan["gaps"],
                if missing > 0 { format!(" · 缺 {missing} 门") } else { String::new() }
            )
        })
        .collect::<Vec<_>>()
        .join("；");
    with_items(format!("{summary}（{}）", snapshot_note(&snap)), json!(plans))
}

// ------------------------------------------------------------------ 测试
// ---------------------------------------------------------------- Agent 沙箱

fn sandbox_list(args: &Value) -> Value {
    let path = arg_str(args, "path");
    match crate::sandbox::list(&path) {
        Ok(value) => {
            let count = value
                .get("entries")
                .and_then(|one| one.as_array())
                .map(|one| one.len())
                .unwrap_or(0);
            json!({ "ok": true, "summary": format!("沙箱里有 {count} 项"), "entries": value.get("entries").cloned().unwrap_or(json!([])) })
        }
        Err(err) => fail(err),
    }
}

/// 查通讯录（**必须先被用户授权**：`ai_contacts_allowed`）
fn contacts_search(store: &Store, args: &Value) -> Value {
    if !crate::student::ai_allowed(store) {
        return fail("用户没有允许读取通讯录（AI 页面里的「允许读取通讯录」默认是关的）");
    }
    let keyword = arg_str(args, "keyword");
    let limit = arg_i64(args, "limit", 10).clamp(1, 50) as usize;
    let rows = crate::student::search_for_ai(store, &keyword, limit);
    if rows.is_empty() {
        return with_items(
            if keyword.trim().is_empty() {
                "通讯录里还没有人".to_string()
            } else {
                format!("通讯录里没找到「{keyword}」")
            },
            json!([]),
        );
    }
    let summary = format!("找到 {} 人", rows.len());
    with_items(summary, json!(rows))
}

fn sandbox_read(args: &Value) -> Value {
    let path = arg_str(args, "path");
    match crate::sandbox::read(&path) {
        Ok(value) => {
            let text = value.get("text").and_then(|one| one.as_str()).unwrap_or("");
            json!({ "ok": true, "summary": format!("读了 {path}（{} 字）", text.chars().count()), "text": text })
        }
        Err(err) => fail(err),
    }
}

fn sandbox_write(args: &Value) -> Value {
    let path = arg_str(args, "path");
    let content = arg_str(args, "content");
    match crate::sandbox::write(&path, &content) {
        Ok(value) => json!({
            "ok": true,
            "summary": format!("写到沙箱 {path}（{} 字）", content.chars().count()),
            "where": value.get("where").cloned().unwrap_or(json!("")),
        }),
        Err(err) => fail(err),
    }
}

fn sandbox_run(store: &Store, args: &Value) -> Value {
    let command = arg_str(args, "command");
    match crate::sandbox::run(store, &command) {
        Ok(value) if value.get("ok") == Some(&json!(true)) => {
            let output = value.get("output").and_then(|one| one.as_str()).unwrap_or("");
            json!({ "ok": true, "summary": format!("命令跑完了（{} 字输出）", output.chars().count()), "output": output })
        }
        Ok(value) => {
            let error = value
                .get("error")
                .and_then(|one| one.as_str())
                .unwrap_or("命令没有成功");
            fail(error.to_string())
        }
        Err(err) => fail(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真数据用例：数据来自临时副本（见 `crate::testdata`），不碰用户的真实库。
    fn real_store() -> Store {
        crate::testdata::real_store("ai_tools")
    }

    #[test]
    fn catalog_has_all_41_tools() {
        let all = catalog();
        println!("工具数：{}", all.len());
        // 旧版 41 个 + 本版新增的 4 个 Agent 沙箱工具 + 1 个通讯录工具 + 3 个选课工具（2026-12-01）
        assert_eq!(all.len(), 49, "工具数量 = 旧版 41 + 沙箱 4 + 通讯录 1 + 选课 3");
        for name in [
            "schedule_list",
            "web_search",
            "zip_extract",
            "mail_send",
            "sandbox_list",
            "sandbox_read",
            "sandbox_write",
            "sandbox_run",
        ] {
            assert!(all.iter().any(|one| one["name"] == name), "缺工具 {name}");
        }
    }

    #[test]
    fn course_tools_hidden_without_capability() {
        let dir = std::env::temp_dir().join(format!("danlume-aitools-course-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_at(&dir.join("lumina.db")).unwrap();
        let names = |defs: Vec<Value>| {
            defs.iter()
                .filter_map(|d| d["function"]["name"].as_str().map(String::from))
                .collect::<Vec<_>>()
        };
        let defs = definitions(&store);
        assert!(!names(defs).iter().any(|n| COURSE_TOOLS.contains(&n.as_str())));
        // 登录 + 有课程能力 → 三个工具都下发
        crate::account::test_login_token(&store);
        store.set_setting("server_capabilities", crate::course_selection::COURSE_SELECTION_CAP).unwrap();
        let defs = definitions(&store);
        let offered = names(defs);
        for name in COURSE_TOOLS {
            assert!(offered.contains(&name.to_string()), "缺 {name}");
        }
        // 目录里始终保留（设置页要显示「需复旦账号」）
        assert!(catalog().iter().any(|one| one["name"] == "course_search"));
        assert!(catalog().iter().any(|one| one["name"] == "course_plan"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn course_tool_dispatch_is_denied_without_capability() {
        let dir = std::env::temp_dir().join(format!("danlume-aitools-course-deny-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_at(&dir.join("lumina.db")).unwrap();
        let out = dispatch(&store, "course_check", &json!({"profile": {}, "codes": "A.01"}));
        assert_eq!(out["ok"], json!(false));
        assert!(out["summary"].as_str().unwrap().contains("复旦"));
        // 登录了但服务端没给能力 → 一样拒绝
        crate::account::test_login_token(&store);
        let out = dispatch(&store, "course_search", &json!({}));
        assert_eq!(out["ok"], json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn course_tool_summaries_use_chinese_days_and_warn_on_stale() {
        // 旧快照（不是今天抓的）要在摘要里说「可能已过时」
        let old = crate::course_selection::Snapshot {
            semester: "529".into(),
            fetched_at: "2026-11-26 10:00:00".into(),
            source: "live".into(),
            ..crate::course_selection::seed_snapshot()
        };
        let note = snapshot_note(&old);
        assert!(note.contains("2026-11-26") && note.contains("过时"), "{note}");
        let fresh = crate::course_selection::Snapshot {
            fetched_at: format!("{} 09:00:00", chrono::Local::now().format("%Y-%m-%d")),
            ..old.clone()
        };
        assert!(!snapshot_note(&fresh).contains("过时"));
        // 摘要里的星期用中文（周几不出现「周1」这种写法）
        let l = crate::course_selection::Lesson {
            code: "A.01".into(),
            course_code: "A".into(),
            blocks: vec![crate::course_selection::Block { weeks: vec![1], weekday: 3, start_unit: 3, end_unit: 5, room: String::new() }],
            ..Default::default()
        };
        let v = l.to_value();
        let day = DAY_CN.get((l.blocks[0].weekday as usize) - 1).copied().unwrap_or("?");
        assert_eq!(day, "三");
        assert_eq!(v["blocks"][0]["weekday"], json!(3));
    }

    #[test]
    fn course_tools_answer_from_seed_when_capable() {
        let dir = std::env::temp_dir().join(format!("danlume-aitools-course-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_at(&dir.join("lumina.db")).unwrap();
        crate::account::test_login_token(&store);
        store.set_setting("server_capabilities", crate::course_selection::COURSE_SELECTION_CAP).unwrap();
        store.set_setting("course_last_semester", "529").unwrap();
        let found = dispatch(&store, "course_search", &json!({"keyword": "微积分", "limit": 5}));
        assert_eq!(found["ok"], json!(true), "{found}");
        assert!(found["items"].as_array().unwrap().len() <= 5);
        assert!(found["summary"].as_str().unwrap().contains("示例数据"), "要告诉模型数据来源");
        let checked = dispatch(
            &store,
            "course_check",
            &json!({"profile": {"grade": "2026", "dept": "计算与智能创新学院", "major": "人工智能"},
                    "codes": "MATH10027.14,MATH10027.02"}),
        );
        assert_eq!(checked["ok"], json!(true), "{checked}");
        assert!(checked["summary"].as_str().unwrap().contains("MATH10027.14：能选"), "{checked}");
        let planned = dispatch(
            &store,
            "course_plan",
            &json!({"profile": {"grade": "2026", "dept": "计算与智能创新学院", "major": "人工智能"},
                    "wanted": [{"course_code": "MATH10027"}, {"course_code": "PHYS10002"}],
                    "max_results": 3}),
        );
        assert_eq!(planned["ok"], json!(true), "{planned}");
        // 没学期也没上次 → 明确提示去刷新
        store.set_setting("course_last_semester", "").unwrap();
        let none = dispatch(&store, "course_search", &json!({}));
        assert_eq!(none["ok"], json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn high_risk_tools_are_off_by_default() {
        for name in ["mail_send", "setting_set", "zip_extract", "fs_write", "fs_discard"] {
            assert!(!default_on(name), "{name} 默认应该是关的");
            assert_eq!(risk_of(name), if name == "fs_write" || name == "fs_discard" { "mid" } else { "high" });
        }
    }

    /// 危险工具要真的问用户；拒绝之后确实不执行（用户 2026-11-11 的 J8-3）
    #[test]
    fn approved_tools_ask_the_user_and_respect_denial() {
        let previous = std::env::var_os("LUMINA_DATA_DIR");
        let dir = std::env::temp_dir().join(format!("danlume-tool-ask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("LUMINA_DATA_DIR", &dir);
        let store = Store::open().expect("临时库");
        // 高风险工具默认是关的，先打开，才轮到「问用户」这一步
        let _ = store.set_setting("tool_on_setting_set", "1");

        // 1) 用户拒绝 → 不执行，库里也没变
        let mut asked: Vec<String> = Vec::new();
        let denied = dispatch_approved(
            &store,
            "setting_set",
            &json!({ "key": "weather_city", "value": "北京" }),
            &mut |name, _args| {
                asked.push(name.to_string());
                false
            },
        );
        assert_eq!(asked, vec!["setting_set".to_string()], "危险工具必须先问一次");
        assert_eq!(denied["denied"], json!(true));
        assert_eq!(denied["ok"], json!(false));
        assert!(denied["summary"].as_str().unwrap_or("").contains("没同意"));

        // 2) 用户允许 → 这次真的执行
        let allowed = dispatch_approved(
            &store,
            "setting_set",
            &json!({ "key": "weather_city", "value": "北京" }),
            &mut |_name, _args| true,
        );
        assert_eq!(allowed["ok"], json!(true));
        assert_eq!(store.setting("weather_city").unwrap_or_default(), "北京");

        // 3) 不需要审核的工具根本不打扰用户
        let mut count = 0;
        let _ = dispatch_approved(&store, "time_now", &json!({}), &mut |_name, _args| {
            count += 1;
            true
        });
        assert_eq!(count, 0, "只读工具不该弹审核");

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
        match previous {
            Some(value) => std::env::set_var("LUMINA_DATA_DIR", value),
            None => std::env::remove_var("LUMINA_DATA_DIR"),
        }
    }

    #[test]
    #[ignore = "真数据用例：需要开发机上的真实数据目录（见 crate::testdata）"]
    fn definitions_respect_switches() {
        let store = real_store();
        let defs = definitions(&store);
        println!("给模型的工具数：{}", defs.len());
        assert!(defs.len() <= 41);
        if globally_on(&store) {
            assert!(!defs.is_empty());
            // 高风险默认关：不应该出现在默认的工具列表里
            let names: Vec<String> = defs
                .iter()
                .map(|one| one["function"]["name"].as_str().unwrap_or_default().to_string())
                .collect();
            if !tool_on(&store, "mail_send") {
                assert!(!names.contains(&"mail_send".to_string()));
            }
        }
    }

    #[test]
    #[ignore = "真数据用例：需要开发机上的真实数据目录（见 crate::testdata）"]
    fn dispatch_reads_real_data() {
        let store = real_store();
        let state = dispatch(&store, "app_state", &json!({}));
        println!("app_state: {state}");
        assert_eq!(state["ok"], true);

        let help = dispatch(&store, "tool_help", &json!({}));
        println!("tool_help: {}", help["summary"]);
        assert_eq!(help["ok"], true);

        let now = dispatch(&store, "time_now", &json!({}));
        assert_eq!(now["ok"], true);
        println!("time_now: {}", now["summary"]);

        let events = dispatch(&store, "schedule_list", &json!({}));
        println!("schedule_list: {}", events["summary"]);
        assert_eq!(events["ok"], true);
    }

    #[test]
    fn window_enumeration_works() {
        let titles = collect_window_titles();
        println!("枚举到 {} 个窗口，前 5 个：", titles.len());
        for one in titles.iter().take(5) {
            println!("   · {one}");
        }
        #[cfg(windows)]
        assert!(!titles.is_empty(), "Windows 上应该至少能枚举到几个窗口");
    }

    #[test]
    #[ignore = "真数据用例：需要开发机上的真实数据目录（见 crate::testdata）"]
    fn risky_tools_need_confirm() {
        let store = real_store();
        // pdf_download 默认就是开着的，用它测确认门，避免别的测试同时改开关
        if !tool_on(&store, "pdf_download") {
            println!("本机把 pdf_download 关了，跳过");
            return;
        }
        let result = dispatch(&store, "pdf_download", &json!({ "ids": [1] }));
        println!("没带 confirm：{result}");
        assert_eq!(result["ok"], false);
        assert_eq!(result["needs_confirm"], true);
    }

    #[test]
    #[ignore = "真数据用例：需要开发机上的真实数据目录（见 crate::testdata）"]
    fn disabled_tool_is_refused() {
        let store = real_store();
        if tool_on(&store, "zip_extract") {
            println!("本机开着 zip_extract，跳过这条断言");
            return;
        }
        let result = dispatch(&store, "zip_extract", &json!({ "archive": "x.zip" }));
        assert_eq!(result["ok"], false);
        println!("被拒：{}", result["summary"]);
    }
}
