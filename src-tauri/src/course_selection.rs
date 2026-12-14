//! 选课（复旦全量班次）：抓取 → 解析 → 能否选 → 冲突 → 求解 → 快照。
//!
//! 对应 `docs/superpowers/specs/2026-12-01-course-selection-design.md`。
//! 纯逻辑（时间解析 / 选课条件 / 冲突 / 求解 / 快照编解码）只吃字符串与路径，
//! 方便单测；抓取走 `uis::visit_with_session`，写日历复用 `timetable_remote::import_slots`。
//!
//! 能力门槛：服务端 `/me` 下发 `capabilities`，客户端按 `commerce::has_capability` 判；
//! 不在这里判（命令层与 AI 工具层各自先过一道）。
use serde_json::{json, Value};

/// 随程序附带的 529 示例快照（网页没有成功抓过任何数据时给页面看的「示例数据」，不是实时数据）
pub const SEED_SNAPSHOT: &str = include_str!("../resources/course_seed_529.json");
/// 服务端能力名：有了它才能用选课（页面 / 命令 / AI 工具）
pub const COURSE_SELECTION_CAP: &str = "course_selection";

/// 学生画像。所有字段都是字符串，空串 = 没填（判定时按「未知」处理，不判死）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    pub grade: String,
    pub dept: String,
    pub major: String,
    pub train_type: String,
    pub gender: String,
    pub category: String,
    pub degree_student: String,
    pub level: String,
}

impl Profile {
    /// 键名：grade / dept / major / train_type / gender / category / degree_student / level
    /// （数字与布尔也接受，转成字符串；缺的字段当没填）
    pub fn from_value(value: &Value) -> Profile {
        let text = |key: &str| match value.get(key) {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => String::new(),
        };
        Profile {
            grade: text("grade"),
            dept: text("dept"),
            major: text("major"),
            train_type: text("train_type"),
            gender: text("gender"),
            category: text("category"),
            degree_student: text("degree_student"),
            level: text("level"),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "grade": self.grade,
            "dept": self.dept,
            "major": self.major,
            "train_type": self.train_type,
            "gender": self.gender,
            "category": self.category,
            "degree_student": self.degree_student,
            "level": self.level,
        })
    }
}

/// 一个上课时段：哪些周、星期几、第几节到第几节。
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// 周次（升序去重，1..=30）
    pub weeks: Vec<u8>,
    /// 1 = 星期一 … 7 = 星期日
    pub weekday: u8,
    pub start_unit: u8,
    pub end_unit: u8,
    pub room: String,
}

impl Block {
    pub fn to_value(&self) -> Value {
        json!({
            "weeks": self.weeks,
            "weekday": self.weekday,
            "startUnit": self.start_unit,
            "endUnit": self.end_unit,
            "room": self.room,
        })
    }
}

/// 教务「上课时间」文本的解析结果（示例：`1~15(单)周 星期五 6~7节 周雅倩; 2~16(双)周 …`）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedTime {
    pub blocks: Vec<Block>,
    pub teachers: Vec<String>,
    /// 看不懂的块，原样留着（页面显示「时间看不懂」，不静默丢弃）
    pub unparsed: Vec<String>,
}

const CN_DAYS: [char; 7] = ['一', '二', '三', '四', '五', '六', '日'];

/// 安全取 `text[pos..]`（pos 越界或不在字符边界上时返回空串）
fn tail(text: &str, pos: usize) -> &str {
    if pos >= text.len() || !text.is_char_boundary(pos) {
        return "";
    }
    &text[pos..]
}

fn is_ascii_digit_at(text: &str, pos: usize) -> bool {
    tail(text, pos)
        .chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
}

/// 读一个十进制数字，返回 (数值, 消耗的字节数)
fn read_number(text: &str, pos: usize) -> Option<(u32, usize)> {
    let digits: String = tail(text, pos)
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok().map(|n| (n, digits.len()))
}

/// 读一个 `(单)` / `(双)` 标记（半角/全角括号），返回 (1=单, 2=双) 与消耗的字节数
fn read_parity(text: &str, pos: usize) -> Option<(u8, usize)> {
    let mut chars = tail(text, pos).chars();
    let open = chars.next()?;
    if open != '(' && open != '（' {
        return None;
    }
    let mark = chars.next()?;
    let close = chars.next()?;
    if close != ')' && close != '）' {
        return None;
    }
    let parity = match mark {
        '单' => 1,
        '双' => 2,
        _ => return None,
    };
    Some((parity, open.len_utf8() + mark.len_utf8() + close.len_utf8()))
}

/// 把一个「起点(~终点)(单/双)」段展开成周次
fn expand_weeks(start: u32, end: u32, parity: Option<u8>) -> Vec<u8> {
    let (lo, hi) = (start.min(end), start.max(end));
    let mut out = Vec::new();
    for week in lo..=hi.min(30) {
        let ok = match parity {
            Some(1) => week % 2 == 1,
            Some(2) => week % 2 == 0,
            _ => true,
        };
        if ok {
            out.push(week as u8);
        }
    }
    out
}

/// 读「一个周次段」：`数字 (~ 数字)? ((单|双))? 周`。返回 (周次, 「周」之后的位置)
fn read_week_segment(text: &str, pos: usize) -> Option<(Vec<u8>, usize)> {
    let (a, n) = read_number(text, pos)?;
    let (a, n) = read_number(text, pos)?;
    let mut cursor = pos + n;
    let mut parity = None;
    if let Some((p, n)) = read_parity(text, cursor) {
        parity = Some(p);
        cursor += n;
    }
    let mut end = a;
    if tail(text, cursor).starts_with('~') || tail(text, cursor).starts_with('～') {
        let mut c = cursor + '~'.len_utf8();
        let (b, n) = read_number(text, c)?;
        c += n;
        end = b;
        if let Some((p, _n)) = read_parity(text, c) {
            parity = parity.or(Some(p));
            c += _n;
        }
        cursor = c;
    }
    // 「周」可以省略：`1~5,11~16周` 里第一段就是 `1~5` 直接接 `,`
    let at_week = tail(text, cursor).starts_with('周');
    let at_comma = tail(text, cursor).starts_with(',') || tail(text, cursor).starts_with('，');
    if !at_week && !at_comma {
        return None;
    }
    if at_week {
        cursor += '周'.len_utf8();
    }
    Some((expand_weeks(a, end, parity), cursor))
}

/// 从 `pos` 开始找「周次串」：一段或多段（`,` 相连），返回 (周次, 最后一个「周」之后的位置)。
/// 只在「,」后面确实还是一段周次时才连接（保证循环一定前进）。
fn scan_weeks(text: &str, pos: usize) -> Option<(Vec<u8>, usize)> {
    let (mut weeks, mut cursor) = read_week_segment(text, pos)?;
    for _round in 0..8 {
        if !(tail(text, cursor).starts_with(',') || tail(text, cursor).starts_with('，')) {
            break;
        }
        let next = cursor + ','.len_utf8();
        let Some((more, end)) = read_week_segment(text, next) else {
            break;
        };
        weeks.extend(more);
        cursor = end;
    }
    // 省略「周」写法的最后一段之后可能还跟着「周」（`1~5,11~16周` 的第二段已经吃掉了；`1,2周` 同理）
    if tail(text, cursor).starts_with('周') {
        cursor += '周'.len_utf8();
    }
    weeks.sort_unstable();
    weeks.dedup();
    Some((weeks, cursor))
}

/// 从 `pos` 开始找「星期X / 周X」：返回 (1..=7, 结束位置)
fn scan_day(text: &str, pos: usize) -> Option<(u8, usize)> {
    let mut cursor = pos;
    if tail(text, pos).starts_with("星期") {
        cursor += "星期".len();
    } else if tail(text, pos).starts_with('周') && !is_ascii_digit_at(text, pos + '周'.len_utf8()) {
        // 「周X」：后面的字必须是星期字，不是数字（数字那是周次）
        cursor += '周'.len_utf8();
    } else {
        return None;
    }
    let ch = tail(text, cursor).chars().next()?;
    let day = if ch == '天' {
        7
    } else {
        CN_DAYS.iter().position(|d| *d == ch)? as u8 + 1
    };
    Some((day, cursor + ch.len_utf8()))
}

/// 从 `pos` 开始找「数字 (~ 数字)? 节」：返回 (起始节, 结束节, 结束位置)
fn scan_units(text: &str, pos: usize) -> Option<(u8, u8, usize)> {
    let (a, n) = read_number(text, pos)?;
    let mut cursor = pos + n;
    let mut end = a;
    let rest = tail(text, cursor);
    if rest.starts_with('~') || rest.starts_with('～') || rest.starts_with('-') {
        let step = rest.chars().next()?.len_utf8();
        if let Some((b, m)) = read_number(text, cursor + step) {
            end = b;
            cursor += step + m;
        }
    }
    if !tail(text, cursor).starts_with('节') {
        return None;
    }
    cursor += '节'.len_utf8();
    Some((
        a.min(end).min(255) as u8,
        a.max(end).min(255) as u8,
        cursor,
    ))
}

/// 从 `pos` 跳过空白与连接符（「，、和及」），返回下一个非空白字符的位置
fn skip_gap(text: &str, pos: usize) -> usize {
    let mut cursor = pos;
    for ch in tail(text, pos).chars() {
        if ch.is_whitespace() || matches!(ch, '，' | ',' | '、' | '和' | '及') {
            cursor += ch.len_utf8();
        } else {
            break;
        }
    }
    cursor
}

/// 解析教务的「上课时间」文本（多个时段以 `;` 分隔，每段含 周次 + 星期 + 节次，末尾是老师）
pub fn parse_time_text(text: &str) -> ParsedTime {
    let mut out = ParsedTime::default();
    for raw in text.split(';') {
        let chunk = raw.trim();
        if chunk.is_empty() {
            continue;
        }
        let Some((weeks, cursor)) = scan_weeks(chunk, skip_gap(chunk, 0)) else {
            out.unparsed.push(chunk.to_string());
            continue;
        };
        let Some((weekday, after_day)) = scan_day(chunk, skip_gap(chunk, cursor)) else {
            out.unparsed.push(chunk.to_string());
            continue;
        };
        let Some((start_unit, end_unit, after_units)) =
            scan_units(chunk, skip_gap(chunk, after_day))
        else {
            out.unparsed.push(chunk.to_string());
            continue;
        };
        let teacher = tail(chunk, after_units).trim().to_string();
        if !teacher.is_empty() && !out.teachers.contains(&teacher) {
            out.teachers.push(teacher);
        }
        out.blocks.push(Block {
            weeks,
            weekday,
            start_unit,
            end_unit,
            room: String::new(),
        });
    }
    out
}

/// 一个教学班（课序号级）：`code` 形如 `MATH10027.14`，`course_code` 是课程代码 `MATH10027`。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lesson {
    pub lesson_id: String,
    pub code: String,
    pub course_code: String,
    pub name: String,
    pub credits: Option<f64>,
    pub teachers: Vec<String>,
    pub dept: String,
    pub exam: String,
    pub std_count: Option<i64>,
    pub limit_count: Option<i64>,
    /// 教务原始选课条件文本（永远原样保留，AI 与用户都能看到）
    pub sel: String,
    pub blocks: Vec<Block>,
    /// 看不懂的时间块（原样）
    pub unparsed: Vec<String>,
}

impl Lesson {
    pub fn to_value(&self) -> Value {
        json!({
            "lessonId": self.lesson_id,
            "code": self.code,
            "courseCode": self.course_code,
            "name": self.name,
            "credits": self.credits,
            "teachers": self.teachers,
            "dept": self.dept,
            "exam": self.exam,
            "stdCount": self.std_count,
            "limitCount": self.limit_count,
            "sel": self.sel,
            "blocks": self.blocks.iter().map(|b| b.to_value()).collect::<Vec<_>>(),
            "unparsed": self.unparsed,
        })
    }

    pub fn from_value(v: &Value) -> Lesson {
        let text = |key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        let strs = |key: &str| {
            v.get(key)
                .and_then(|x| x.as_array())
                .map(|rows| rows.iter().filter_map(|r| r.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let num = |key: &str| v.get(key).and_then(|x| x.as_i64());
        Lesson {
            lesson_id: text("lessonId"),
            code: text("code"),
            course_code: text("courseCode"),
            name: text("name"),
            credits: v.get("credits").and_then(|x| x.as_f64()),
            teachers: strs("teachers"),
            dept: text("dept"),
            exam: text("exam"),
            std_count: num("stdCount"),
            limit_count: num("limitCount"),
            sel: text("sel"),
            blocks: v
                .get("blocks")
                .and_then(|x| x.as_array())
                .map(|rows| rows.iter().filter_map(block_from_value).collect())
                .unwrap_or_default(),
            unparsed: strs("unparsed"),
        }
    }
}

fn block_from_value(v: &Value) -> Option<Block> {
    Some(Block {
        weeks: v
            .get("weeks")?
            .as_array()?
            .iter()
            .filter_map(|w| w.as_u64().map(|n| n as u8))
            .collect(),
        weekday: v.get("weekday")?.as_u64()? as u8,
        start_unit: v.get("startUnit")?.as_u64()? as u8,
        end_unit: v.get("endUnit")?.as_u64()? as u8,
        room: v.get("room").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
    })
}

/// 选课条件里的一个条件项，例如 `年级包含：2025,2026`
#[derive(Debug, Clone, PartialEq)]
pub struct Cond {
    /// 原始键：`年级包含` / `年级不包含` / `院系包含` / `专业包含` / `培养类型包含` / `性别包含` /
    /// `学生类别包含` / `是否学历生包含` / `学历层次包含`
    pub key: String,
    pub values: Vec<String>,
    pub negated: bool,
}

/// 选课条件里以「适用业务类型：」开头的一段；段间是**或**，段内是**且**
#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    pub biz_type: String,
    pub conds: Vec<Cond>,
}

/// 选课条件的一处判定结果
#[derive(Debug, Clone, PartialEq)]
pub struct Reason {
    pub key: String,
    /// pass / fail / unknown / priority
    pub effect: String,
    pub text: String,
}

/// 「我能不能选这个班次」
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// ok（能选）/ maybe（可能能选，有没核对的项）/ no（不能选）
    pub level: String,
    pub reasons: Vec<Reason>,
    pub matched_branch: Option<usize>,
}

impl Verdict {
    pub fn to_value(&self) -> Value {
        json!({
            "level": self.level,
            "reasons": self.reasons.iter().map(|r| json!({
                "key": r.key, "effect": r.effect, "text": r.text
            })).collect::<Vec<_>>(),
            "matchedBranch": self.matched_branch,
        })
    }
}

/// 本科线 / 研究生线（按「适用业务类型」分）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteKind {
    Ug,
    Pg,
}

/// 一段选课条件归哪条线：「适用业务类型」含「研究生」→ 研究生线
pub fn route_kind_of(branch: &Branch) -> RouteKind {
    // 「本研融通」本科生为主 → 本科线；只有精确的「研究生」才是研究生线。
    // 其它写法（如「研究生课程补修」）按本科线放，但 route_for 会把理由写成「未识别」。
    if branch.biz_type.trim() == "研究生" {
        RouteKind::Pg
    } else {
        RouteKind::Ug
    }
}

/// 画像的学历层次是不是研究生（空 = 未知）
fn level_is_pg(level: &str) -> Option<bool> {
    let text = level.trim();
    if text.is_empty() {
        return None;
    }
    Some(text.contains("硕士") || text.contains("博士") || text.contains("研究生"))
}

/// 把 `label：值1,值2` 形式的选课条件文本切成段与条件项。空文本 → 空 vec（无限制）
pub fn parse_sel(sel: &str) -> Vec<Branch> {
    const KEYS: [&str; 17] = [
        "年级不包含", "年级包含", "院系不包含", "院系包含", "专业不包含", "专业包含",
        "培养类型不包含", "培养类型包含", "学生类别不包含", "学生类别包含", "是否学历生不包含",
        "是否学历生包含", "学历层次不包含", "学历层次包含", "性别不包含", "性别包含",
        "适用业务类型",
    ];
    // 找出所有「键 + 冒号」出现的位置（键前面必须是空白或开头）
    let mut marks: Vec<(usize, usize, &str)> = Vec::new();
    for key in KEYS {
        let mut from = 0;
        while let Some(pos) = sel[from..].find(key) {
            let at = from + pos;
            let boundary = at == 0
                || sel[..at]
                    .chars()
                    .next_back()
                    .map(|c| c.is_whitespace())
                    .unwrap_or(true);
            let after = &sel[at + key.len()..];
            if boundary && (after.starts_with('：') || after.starts_with(':')) {
                marks.push((at, at + key.len() + '：'.len_utf8(), key));
            }
            from = at + key.len();
        }
    }
    marks.sort_by_key(|(at, _, _)| *at);
    // 同一位置可能同时命中「年级不包含」与某个更短的前缀？键都以空白开头且后面紧跟冒号，不会重叠。
    let mut out: Vec<Branch> = Vec::new();
    let mut current = Branch { biz_type: String::new(), conds: Vec::new() };
    for (index, (_at, value_start, key)) in marks.iter().enumerate() {
        let value_end = marks
            .get(index + 1)
            .map(|(next_at, _, _)| *next_at)
            .unwrap_or(sel.len());
        let value = sel[*value_start..value_end].trim();
        if *key == "适用业务类型" {
            if !current.biz_type.is_empty() || !current.conds.is_empty() {
                out.push(current);
            }
            current = Branch { biz_type: value.to_string(), conds: Vec::new() };
        } else {
            current.conds.push(Cond {
                key: key.to_string(),
                values: value
                    .split([',', '，'])
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                    .collect(),
                negated: key.ends_with("不包含"),
            });
        }
    }
    if !current.biz_type.is_empty() || !current.conds.is_empty() {
        out.push(current);
    }
    out
}

fn profile_field<'a>(profile: &'a Profile, key: &str) -> &'a str {
    let base = if let Some(stripped) = key.strip_suffix("不包含") {
        stripped
    } else if let Some(stripped) = key.strip_suffix("包含") {
        stripped
    } else {
        key
    };
    match base {
        "年级" => &profile.grade,
        "院系" => &profile.dept,
        "专业" => &profile.major,
        "培养类型" => &profile.train_type,
        "性别" => &profile.gender,
        "学生类别" => &profile.category,
        "是否学历生" => &profile.degree_student,
        "学历层次" => &profile.level,
        _ => "",
    }
}

/// 值列表里有一项等于画像值，或是「画像值(…」的前缀（如 人工智能 对 人工智能(领军班)）
fn value_matches(values: &[String], mine: &str) -> bool {
    let mine = mine.trim();
    if mine.is_empty() {
        return false;
    }
    values.iter().any(|v| {
        let v = v.trim();
        v == mine || v.starts_with(&format!("{mine}(")) || v.starts_with(&format!("{mine}（")) || mine.starts_with(&format!("{v}("))
    })
}

/// 判定一段选课条件。返回 None 表示这一段不属于该线（本/研不适用 —— 由调用方按线过滤）
pub fn check_lesson_branch(lesson: &Lesson, profile: &Profile, branch: &Branch) -> Option<Verdict> {
    let _ = lesson;
    let mut reasons: Vec<Reason> = Vec::new();
    let mut failed = false;
    let mut unknown = false;
    let mut has_pass = false;
    let mut priority = false;
    let mut grade_selected = String::new();
    for cond in &branch.conds {
        let mine = profile_field(profile, &cond.key);
        if mine.trim().is_empty() {
            unknown = true;
            reasons.push(Reason {
                key: cond.key.clone(),
                effect: "unknown".into(),
                text: format!("没填{}，无法核对（条件：{}）", cond.key.trim_end_matches("包含").trim_end_matches("不包含"), cond.values.join(",")),
            });
            continue;
        }
        let hit = value_matches(&cond.values, mine);
        if cond.negated {
            if hit {
                failed = true;
                reasons.push(Reason {
                    key: cond.key.clone(),
                    effect: "fail".into(),
                    text: format!("{} 列在「{}」里", mine, cond.key),
                });
            } else {
                has_pass = true;
            }
        } else if hit {
            has_pass = true;
            reasons.push(Reason { key: cond.key.clone(), effect: "pass".into(), text: format!("{mine} 在「{}」内", cond.key) });
        } else if cond.key == "年级包含" {
            // 年级包含是**优先级**：不匹配不算禁止
            priority = true;
            grade_selected = cond.values.join(",");
        } else {
            failed = true;
            reasons.push(Reason {
                key: cond.key.clone(),
                effect: "fail".into(),
                text: format!("{mine} 不在「{}：{}」内", cond.key, cond.values.join(",")),
            });
        }
    }
    if failed {
        return Some(Verdict { level: "no".into(), reasons, matched_branch: None });
    }
    // 「年级包含」是优先级：不匹配不判死。只有「年级包含」的段 → 「仅限某年级」。
    if priority {
        let grade_only = branch
            .conds
            .iter()
            .all(|c| c.key == "年级包含" && !c.negated);
        if grade_only {
            // 只有「年级包含」的段 = 面向那个年级开设：不是硬禁止，但第一轮基本轮不到
            return Some(Verdict {
                level: "maybe".into(),
                reasons: vec![Reason {
                    key: "年级包含".into(),
                    effect: "priority".into(),
                    text: format!("只写了「年级包含：{grade_selected}」，你不在里面，第一轮可能排不上"),
                }],
                matched_branch: None,
            });
        }
        reasons.push(Reason {
            key: "年级包含".into(),
            effect: "priority".into(),
            text: "非本年级优先，第一轮可能排不上".into(),
        });
    }
    let level = if unknown || priority { "maybe" } else { "ok" };
    Some(Verdict { level: level.into(), reasons, matched_branch: None })
}

/// 判定「我能不能选这个班次」（不限本/研线；空条件 = 无限制）。
/// 规则：段间或、段内且；年级包含是优先级；画像没填的项按未知（降为 maybe）；
/// 每一段都只有「年级包含」且都不匹配时判「仅限指定年级」。
pub fn check_lesson(lesson: &Lesson, profile: &Profile) -> Verdict {
    let branches = parse_sel(&lesson.sel);
    if branches.is_empty() {
        return Verdict { level: "ok".into(), reasons: Vec::new(), matched_branch: None };
    }
    let mut best: Option<(usize, Verdict)> = None;
    let mut failures: Vec<Reason> = Vec::new();
    let mut priorities: Vec<Reason> = Vec::new();
    for (index, branch) in branches.iter().enumerate() {
        let Some(verdict) = check_lesson_branch(lesson, profile, branch) else {
            continue;
        };
        match verdict.level.as_str() {
            "no" => {
                // 「仅限某年级」的段只是不适用，不是别的段的失败理由
                for reason in verdict.reasons {
                    if reason.effect == "priority" {
                        priorities.push(reason);
                    } else if !reason.text.starts_with("仅限") {
                        failures.push(reason);
                    }
                }
            }
            _ => {
                priorities.extend(verdict.reasons.iter().filter(|r| r.effect == "priority").cloned());
                let better = match &best {
                    None => true,
                    Some((_, current)) => verdict.level == "ok" && current.level != "ok",
                };
                if better {
                    best = Some((index, verdict.clone()));
                }
            }
        }
    }
    if let Some((index, mut verdict)) = best {
        verdict.matched_branch = Some(index);
        // 别的段写了「年级优先」而你不在里面：不是禁止，但要说出来，并降为「可能能选」
        if let Some(prio) = priorities.into_iter().next() {
            if verdict.level == "ok" {
                verdict.level = "maybe".into();
            }
            if !verdict.reasons.iter().any(|r| r.effect == "priority") {
                verdict.reasons.push(prio);
            }
        }
        return verdict;
    }
    if failures.is_empty() {
        return Verdict { level: "ok".into(), reasons: Vec::new(), matched_branch: None };
    }
    Verdict { level: "no".into(), reasons: failures, matched_branch: None }
}

/// 按本/研线判定：不属于该线的段不参与（见 `route_kind_of`）。
/// 画像学历层次未知时两条线都纳入（结果仍可能降为 maybe）。
pub fn check_lesson_for_route(lesson: &Lesson, profile: &Profile, route: RouteKind) -> Verdict {
    match level_is_pg(&profile.level) {
        Some(true) if route == RouteKind::Ug => {
            return Verdict {
                level: "no".into(),
                reasons: vec![Reason {
                    key: "适用业务类型".into(),
                    effect: "fail".into(),
                    text: "研究生课程，本科生选不了（可把学历层次填成研究生再看）".into(),
                }],
                matched_branch: None,
            }
        }
        Some(false) if route == RouteKind::Pg => {
            // 本科课程：研究生线里同样按本科段判（两条线对本科课程给出同一结论）
            return check_lesson(lesson, profile);
        }
        _ => {}
    }
    let branches = parse_sel(&lesson.sel);
    let applicable: Vec<&Branch> = branches.iter().filter(|b| route_kind_of(b) == route).collect();
    if branches.is_empty() {
        return Verdict { level: "ok".into(), reasons: Vec::new(), matched_branch: None };
    }
    if applicable.is_empty() {
        let (level, effect, text) = if level_is_pg(&profile.level).is_none() {
            ("maybe", "unknown", "本班次写的是研究生课程；学历层次没填，先按「可能能选」处理")
        } else {
            ("no", "fail", "本班次只对研究生开放")
        };
        return Verdict {
            level: level.into(),
            reasons: vec![Reason { key: "适用业务类型".into(), effect: effect.into(), text: text.into() }],
            matched_branch: None,
        };
    }
    let mut filtered = lesson.clone();
    filtered.sel = applicable
        .iter()
        .map(|b| format!("适用业务类型：{} {}", b.biz_type, b.conds.iter()
            .map(|c| format!("{}：{}", c.key, c.values.join(",")))
            .collect::<Vec<_>>().join(" ")))
        .collect::<Vec<_>>()
        .join(" ");
    check_lesson(&filtered, profile)
}

/// 两节课撞在一起：哪两门（课序号）、星期几、节次区间、重合的周次
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub a: String,
    pub b: String,
    pub weekday: u8,
    pub start_unit: u8,
    pub end_unit: u8,
    pub weeks: Vec<u8>,
}

impl Conflict {
    pub fn to_value(&self) -> Value {
        json!({
            "a": self.a, "b": self.b, "weekday": self.weekday,
            "startUnit": self.start_unit, "endUnit": self.end_unit, "weeks": self.weeks,
        })
    }
}

/// 两个时段是否相撞：同一天、节次区间相交、周次有交集
pub fn block_clash(x: &Block, y: &Block) -> bool {
    if x.weekday != y.weekday || x.start_unit > y.end_unit || y.start_unit > x.end_unit {
        return false;
    }
    x.weeks.iter().any(|w| y.weeks.contains(w))
}

fn weeks_intersection(x: &[u8], y: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = x.iter().copied().filter(|w| y.contains(w)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// 一组班次里所有相撞的班次对（同一班次内部的多个时段不互比）
pub fn conflicts(lessons: &[Lesson]) -> Vec<Conflict> {
    let mut out = Vec::new();
    for i in 0..lessons.len() {
        for j in (i + 1)..lessons.len() {
            let mut reported_current: Vec<String> = Vec::new();
            for x in &lessons[i].blocks {
                for y in &lessons[j].blocks {
                    if !block_clash(x, y) {
                        continue;
                    }
                    let weeks = weeks_intersection(&x.weeks, &y.weeks);
                    let key = format!("{}|{}|{}", x.weekday, x.start_unit.max(y.start_unit), x.end_unit.min(y.end_unit));
                    if reported_current.contains(&key) {
                        continue;
                    }
                    reported_current.push(key);
                    out.push(Conflict {
                        a: lessons[i].code.clone(),
                        b: lessons[j].code.clone(),
                        weekday: x.weekday,
                        start_unit: x.start_unit.max(y.start_unit),
                        end_unit: x.end_unit.min(y.end_unit),
                        weeks,
                    });
                }
            }
        }
    }
    out
}

/// 一个学期的全量班次快照：要么是实时抓的（source=live），要么是随程序附带的示例（source=seed）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub semester: String,
    /// `YYYY-MM-DD HH:MM:SS`；示例数据为空
    pub fetched_at: String,
    pub source: String,
    pub lessons: Vec<Lesson>,
    pub unparsed: Vec<String>,
}

impl Snapshot {
    pub fn to_value(&self) -> Value {
        json!({
            "semester": self.semester,
            "fetched_at": self.fetched_at,
            "source": self.source,
            "lessons": self.lessons.iter().map(|l| l.to_value()).collect::<Vec<_>>(),
            "unparsed": self.unparsed,
        })
    }

    pub fn from_value(v: &Value) -> Result<Snapshot, String> {
        let text = |key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        let lessons = v
            .get("lessons")
            .and_then(|x| x.as_array())
            .ok_or_else(|| "快照缺少 lessons".to_string())?
            .iter()
            .map(Lesson::from_value)
            .collect::<Vec<_>>();
        let source = {
            let s = text("source");
            if s.is_empty() { "live".to_string() } else { s }
        };
        Ok(Snapshot {
            semester: text("semester"),
            fetched_at: text("fetched_at"),
            source,
            lessons,
            unparsed: v
                .get("unparsed")
                .and_then(|x| x.as_array())
                .map(|rows| rows.iter().filter_map(|r| r.as_str().map(String::from)).collect())
                .unwrap_or_default(),
        })
    }
}

/// 种子（示例）快照：随程序附带的那份 529 数据
pub fn seed_snapshot() -> Snapshot {
    let v: Value = serde_json::from_str(SEED_SNAPSHOT).expect("种子快照必须是合法 JSON（单测锁定）");
    Snapshot::from_value(&v).expect("种子快照结构固定")
}

/// 快照文件：`<dir>/course_snapshots/<学期>.json`（学期号只含数字字母，防路径拼接）
pub fn snapshot_path(dir: &std::path::Path, semester: &str) -> std::path::PathBuf {
    let safe: String = semester
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    dir.join("course_snapshots").join(format!("{safe}.json"))
}

/// 原子写：先写 `.tmp` 再改名，写一半崩了不会留下坏缓存
pub fn save_snapshot(dir: &std::path::Path, snap: &Snapshot) -> Result<(), String> {
    let path = snapshot_path(dir, &snap.semester);
    let parent = path.parent().ok_or_else(|| "快照路径不对".to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("建快照目录失败：{e}"))?;
    let text = serde_json::to_string_pretty(&snap.to_value()).map_err(|e| format!("快照序列化失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写快照失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换快照失败：{e}"))
}

pub fn load_snapshot_file(path: &std::path::Path) -> Result<Snapshot, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("快照读不出来：{e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("快照不是合法 JSON：{e}"))?;
    Snapshot::from_value(&v)
}

/// 读某学期的数据：先看本地缓存（学期必须一致），没有再退回种子（只有种子那个学期有）。
/// 返回 (快照, "cache" 或 "seed")
pub fn read_snapshot(dir: &std::path::Path, semester: &str) -> Option<(Snapshot, String)> {
    if let Ok(snap) = load_snapshot_file(&snapshot_path(dir, semester)) {
        if snap.semester == semester && !snap.lessons.is_empty() {
            return Some((snap, "cache".to_string()));
        }
    }
    let seed = seed_snapshot();
    if seed.semester == semester {
        return Some((seed, "seed".to_string()));
    }
    None
}

/// 本/研线 + 理由（页面的两个标签页按它分）
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub kind: RouteKind,
    pub reason: String,
}

impl Route {
    pub fn to_value(&self) -> Value {
        json!({
            "kind": match self.kind { RouteKind::Ug => "ug", RouteKind::Pg => "pg" },
            "reason": self.reason,
        })
    }
}

/// 按「适用业务类型」归线：全部段都是研究生 → 研究生线，否则本科线
pub fn route_for(lesson: &Lesson) -> Route {
    let branches = parse_sel(&lesson.sel);
    if branches.is_empty() {
        return Route { kind: RouteKind::Ug, reason: "无选课条件（归本科线）".into() };
    }
    let mut unknown: Vec<String> = Vec::new();
    for branch in &branches {
        let biz = branch.biz_type.trim();
        if !biz.is_empty() && biz != "本研融通" && biz != "研究生" {
            unknown.push(biz.to_string());
        }
    }
    let all_pg = branches.iter().all(|b| route_kind_of(b) == RouteKind::Pg);
    let reason = if !unknown.is_empty() {
        format!("含未识别的业务类型：{}（先归本科线）", unknown.join("、"))
    } else if all_pg {
        "研究生课程（适用业务类型：研究生）".to_string()
    } else {
        "本科课程（适用业务类型：本研融通）".to_string()
    };
    Route {
        kind: if all_pg { RouteKind::Pg } else { RouteKind::Ug },
        reason,
    }
}

fn strip_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace('\u{3000}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn dig<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = v;
    for key in path {
        current = current.get(*key)?;
    }
    if current.is_null() {
        None
    } else {
        Some(current)
    }
}

fn dig_text(v: &Value, paths: &[&[&str]]) -> String {
    for path in paths {
        if let Some(found) = dig(v, path) {
            if let Some(text) = found.as_str() {
                if !text.trim().is_empty() {
                    return text.trim().to_string();
                }
            }
            if let Some(n) = found.as_i64() {
                return n.to_string();
            }
        }
    }
    String::new()
}

fn dig_num(v: &Value, paths: &[&[&str]]) -> Option<i64> {
    for path in paths {
        if let Some(found) = dig(v, path) {
            if let Some(n) = found.as_i64() {
                return Some(n);
            }
            if let Some(text) = found.as_str() {
                if let Ok(n) = text.trim().parse::<i64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 在 JSON 里找出第一条数组（最多钻 3 层），兼容 `{data:[…]}` / `{result:{records:[…]}}` 这类外形
fn find_rows(v: &Value, depth: usize) -> Option<&Vec<Value>> {
    if let Some(rows) = v.as_array() {
        // 空数组（例如顶层的 `_sorts_: []`）不算「找到了班次数组」——serde_json 的 Map 是 BTreeMap，
        // 字典序里 `_sorts_` 排在 `data` 前面，之前会拿到空数组就返回 → 3000 条班次解析成 0 条。
        if rows.is_empty() {
            return None;
        }
        return Some(rows);
    }
    if depth == 0 {
        return None;
    }
    let map = v.as_object()?;
    for (_k, child) in map {
        if let Some(rows) = find_rows(child, depth - 1) {
            return Some(rows);
        }
    }
    None
}

/// 解析全量班次接口的 JSON。字段按手册 §2.3 的多组键名容错；缺课序号的记录跳过。
pub fn parse_lesson_search(body: &str) -> Result<Vec<Lesson>, String> {
    let trimmed = body.trim_start();
    if !trimmed.starts_with('{') && !trimmed.starts_with('[') {
        return Err("班次接口返回的不是 JSON（多半是会话过期、被弹回登录页了）".to_string());
    }
    let value: Value = serde_json::from_str(body).map_err(|e| format!("班次接口 JSON 解析失败：{e}"))?;
    let rows = find_rows(&value, 3).ok_or_else(|| "班次接口里没找到班次数组".to_string())?;
    let mut out = Vec::new();
    for row in rows {
        if !row.is_object() {
            continue;
        }
        let code = dig_text(row, &[&["code"], &["code_"], &["lessonCode"], &["lessonNo"]]);
        if code.is_empty() {
            continue;
        }
        let course_code = dig_text(row, &[&["course", "code"], &["courseCode"]])
            .trim()
            .to_string();
        let course_code = if course_code.is_empty() {
            code.split('.').next().unwrap_or("").to_string()
        } else {
            course_code
        };
        let sel = strip_html(&dig_text(row, &[&["selectionLimit"], &["selection"], &["chooseLimit"]]));
        let time_text = dig_text(
            row,
            &[
                &["scheduleText", "dateTimePlacePersonText", "textZh"],
                &["timeText"],
                &["scheduleText", "timeText"],
            ],
        );
        let room = dig_text(row, &[&["scheduleText", "dateTimePlace", "textZh"], &["room"]]);
        let parsed = parse_time_text(&time_text);
        let mut blocks = parsed.blocks;
        if !room.is_empty() {
            for block in &mut blocks {
                block.room = room.clone();
            }
        }
        let mut teachers: Vec<String> = row
            .get("teacherAssignmentList")
            .and_then(|x| x.as_array())
            .map(|rows| {
                rows.iter()
                    .filter_map(|t| dig(t, &["person", "nameZh"]).and_then(|n| n.as_str()).map(String::from))
                    .collect()
            })
            .or_else(|| {
                row.get("teachers").and_then(|x| x.as_array()).map(|rows| {
                    rows.iter()
                        .filter_map(|t| {
                            t.as_str().map(String::from).or_else(|| {
                                dig(t, &["nameZh"]).and_then(|n| n.as_str()).map(String::from)
                            })
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        for t in parsed.teachers {
            if !teachers.contains(&t) {
                teachers.push(t);
            }
        }
        out.push(Lesson {
            lesson_id: {
                let id = dig_text(row, &[&["id"], &["lessonId"]]);
                if id.is_empty() { code.clone() } else { id }
            },
            code,
            course_code,
            name: dig_text(row, &[&["course", "nameZh"], &["courseName"], &["nameZh"], &["name"]]),
            credits: dig(row, &["course", "credits"]).or_else(|| dig(row, &["credits"])).and_then(|v| {
                v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
            }),
            teachers,
            dept: dig_text(row, &[&["departmentName"], &["deptName"], &["course", "departmentName"]]),
            exam: dig_text(row, &[&["examMode", "nameZh"], &["examMode"], &["examName"]]),
            std_count: dig_num(row, &[&["stdCount"], &["takeNumber"], &["selectedCount"]]),
            limit_count: dig_num(row, &[&["limitCount"], &["maxNumber"], &["capacity"]]),
            sel,
            blocks,
            unparsed: parsed.unparsed,
        });
    }
    Ok(out)
}

/// 抓回来的班次整理成快照（保留每条班次，按课程代码、课序号排序；空 lessonId 用课序号补）
pub fn merge_fetched(semester: &str, fetched_at: &str, raw: &[Lesson]) -> Snapshot {
    let mut lessons: Vec<Lesson> = raw.to_vec();
    for lesson in &mut lessons {
        if lesson.lesson_id.is_empty() {
            lesson.lesson_id = lesson.code.clone();
        }
    }
    lessons.sort_by(|a, b| (&a.course_code, &a.code).cmp(&(&b.course_code, &b.code)));
    let unparsed: Vec<String> = lessons
        .iter()
        .flat_map(|l| l.unparsed.iter().map(|u| format!("{} {u}", l.code)))
        .collect();
    Snapshot {
        semester: semester.to_string(),
        fetched_at: fetched_at.to_string(),
        source: "live".to_string(),
        lessons,
        unparsed,
    }
}

/// 自动排课要修的一门课：课程代码 + 可选指定老师 + 是否必选
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanWanted {
    pub course_code: String,
    pub teacher: String,
    pub required: bool,
}

/// 自动排课的偏好
#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    pub avoid_morning: bool,
    pub minimize_gaps: bool,
    /// 0 → 5
    pub max_results: usize,
    /// 0 → 2000（超过就停，返回已有最优）
    pub node_limit: usize,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { avoid_morning: false, minimize_gaps: false, max_results: 5, node_limit: 2000 }
    }
}

impl Prefs {
    pub fn from_value(v: &Value) -> Prefs {
        let flag = |key: &str| v.get(key).and_then(|x| x.as_bool()).unwrap_or(false);
        let count = |key: &str, default: usize| {
            v.get(key)
                .and_then(|x| x.as_u64())
                .map(|n| n as usize)
                .filter(|n| *n > 0)
                .unwrap_or(default)
        };
        Prefs {
            avoid_morning: flag("avoid_morning"),
            minimize_gaps: flag("minimize_gaps"),
            max_results: count("max_results", 5).min(20),
            node_limit: count("node_limit", 2000).min(200_000),
        }
    }
}

/// 一个排课方案
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// 课序号（方案里每个课号正好一个）
    pub lessons: Vec<String>,
    pub conflicts: usize,
    /// 没有可用班次的课号（必选的缺了就不会出方案；可选的会列在这里）
    pub missing: Vec<String>,
    /// 落在第 1–2 节（早八）的块数
    pub morning: usize,
    /// 同一天课与课之间空出的整节数
    pub gaps: usize,
    pub score: i64,
}

impl Plan {
    pub fn to_value(&self) -> Value {
        serde_json::json!({
            "lessons": self.lessons,
            "conflicts": self.conflicts,
            "missing": self.missing,
            "morning": self.morning,
            "gaps": self.gaps,
            "score": self.score,
        })
    }
}

pub struct SolveInput<'a> {
    pub lessons: &'a [Lesson],
    pub profile: &'a Profile,
    pub wanted: &'a [PlanWanted],
    /// 已有占用（例如个人课表），方案不能和它们相撞
    pub busy: &'a [Block],
    pub prefs: &'a Prefs,
}

fn week_extent(blocks: &[&Block]) -> std::collections::BTreeSet<u8> {
    let mut weeks = std::collections::BTreeSet::new();
    for block in blocks {
        weeks.extend(block.weeks.iter().copied());
    }
    weeks
}

/// 空档：同一天按节次排好，相邻两块之间空出的整节数（周次取并集近似，周次不同不算空档）
fn gap_count(blocks: &[Block]) -> usize {
    let mut gaps = 0;
    for day in 1..=7u8 {
        let mut day_blocks: Vec<&Block> = blocks.iter().filter(|b| b.weekday == day).collect();
        if day_blocks.len() < 2 {
            continue;
        }
        day_blocks.sort_by_key(|b| b.start_unit);
        for pair in day_blocks.windows(2) {
            let (left, right) = (pair[0], pair[1]);
            let left_weeks = week_extent(&[left]);
            let right_weeks = week_extent(&[right]);
            if left_weeks.is_disjoint(&right_weeks) {
                continue;
            }
            if right.start_unit > left.end_unit + 1 {
                gaps += (right.start_unit - left.end_unit - 1) as usize;
            }
        }
    }
    gaps
}

/// 给一个已定好的班次集合打分（conflicts 只统计方案内部；busy 冲突由求解器保证不出现）
pub fn plan_score(lessons: &[Lesson], wanted: &[PlanWanted], prefs: &Prefs) -> Plan {
    let blocks: Vec<Block> = lessons.iter().flat_map(|l| l.blocks.clone()).collect();
    let morning = blocks
        .iter()
        .filter(|b| b.start_unit <= 2)
        .count();
    let gaps = gap_count(&blocks);
    let conflicts = conflicts(lessons).len();
    let mut score = 0i64;
    if prefs.avoid_morning {
        score += morning as i64 * 10;
    }
    if prefs.minimize_gaps {
        score += gaps as i64 * 3;
    }
    let _ = wanted;
    Plan {
        lessons: lessons.iter().map(|l| l.code.clone()).collect(),
        conflicts,
        missing: Vec::new(),
        morning,
        gaps,
        score,
    }
}

fn section_fits(lesson: &Lesson, chosen: &[&Lesson], busy: &[Block]) -> bool {
    for block in &lesson.blocks {
        if busy.iter().any(|used| block_clash(block, used)) {
            return false;
        }
        for other in chosen {
            if other.blocks.iter().any(|used| block_clash(block, used)) {
                return false;
            }
        }
    }
    true
}

/// 为什么排不出方案：一门课一句（逐条理由，页面与 AI 都直接显示）
#[derive(Debug, Clone, PartialEq)]
pub struct NoPlanReason {
    pub course_code: String,
    pub reason: String,
}

impl NoPlanReason {
    pub fn to_value(&self) -> Value {
        json!({ "courseCode": self.course_code, "reason": self.reason })
    }
}

/// 逐门检查「有没有可选班次」，给排不出方案时的原因
pub fn why_no_plan(input: &SolveInput) -> Vec<NoPlanReason> {
    let mut out = Vec::new();
    for wanted in input.wanted {
        let same: Vec<&Lesson> = input
            .lessons
            .iter()
            .filter(|l| l.course_code == wanted.course_code)
            .collect();
        if same.is_empty() {
            out.push(NoPlanReason {
                course_code: wanted.course_code.clone(),
                reason: "这个学期没有这门课（课程代码对吗？）".into(),
            });
            continue;
        }
        if !wanted.teacher.is_empty()
            && !same.iter().any(|l| l.teachers.iter().any(|t| t.contains(&wanted.teacher)))
        {
            let names: Vec<String> = same.iter().flat_map(|l| l.teachers.clone()).collect();
            out.push(NoPlanReason {
                course_code: wanted.course_code.clone(),
                reason: format!(
                    "没有「{}」老师的班次（本学期的老师：{}）",
                    wanted.teacher,
                    names.join("、")
                ),
            });
            continue;
        }
        let evaluated: Vec<(&Lesson, Verdict)> = same
            .iter()
            .map(|l| (*l, check_lesson_for_route(l, input.profile, route_for(l).kind)))
            .collect();
        let usable: Vec<&(&Lesson, Verdict)> = evaluated
            .iter()
            .filter(|(l, v)| v.level != "no" && !l.blocks.is_empty() && (wanted.teacher.is_empty() || l.teachers.iter().any(|t| t.contains(&wanted.teacher))))
            .collect();
        if usable.is_empty() {
            let sample = evaluated
                .iter()
                .find(|(_, v)| v.level == "no")
                .and_then(|(_, v)| v.reasons.iter().find(|r| r.effect == "fail"))
                .map(|r| r.text.clone())
                .unwrap_or_else(|| "班次时间未知".to_string());
            out.push(NoPlanReason {
                course_code: wanted.course_code.clone(),
                reason: format!("所有班次都不能选（例如：{sample}）"),
            });
            continue;
        }
        // 有可选班次，但都被已有占用挡住？
        if usable
            .iter()
            .all(|(l, _)| !section_fits(l, &[], input.busy))
        {
            out.push(NoPlanReason {
                course_code: wanted.course_code.clone(),
                reason: "可选班次都和你已有的课冲突".into(),
            });
        }
    }
    out
}

/// 自动排课：每门课挑一个「能选」的班次，互不冲突，按偏好取前几个方案。
/// 候选少的课先排；超过 `node_limit` 个节点就停（返回已找到的最优）。
pub fn solve_plan(input: &SolveInput) -> Vec<Plan> {
    let max_results = if input.prefs.max_results == 0 { 5 } else { input.prefs.max_results };
    let node_limit = if input.prefs.node_limit == 0 { 2000 } else { input.prefs.node_limit };
    // 每门课的可选班次
    let mut tasks: Vec<(PlanWanted, Vec<&Lesson>)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for wanted in input.wanted {
        let candidates: Vec<&Lesson> = input
            .lessons
            .iter()
            .filter(|l| l.course_code == wanted.course_code)
            .filter(|l| wanted.teacher.is_empty() || l.teachers.iter().any(|t| t.contains(&wanted.teacher)))
            .filter(|l| check_lesson_for_route(l, input.profile, route_for(l).kind).level != "no")
            .filter(|l| !l.blocks.is_empty())
            .collect();
        if candidates.is_empty() {
            if wanted.required {
                return Vec::new();
            }
            missing.push(wanted.course_code.clone());
            continue;
        }
        tasks.push((wanted.clone(), candidates));
    }
    tasks.sort_by_key(|(_, c)| c.len());
    let mut chosen: Vec<&Lesson> = Vec::new();
    let mut found: Vec<Vec<&Lesson>> = Vec::new();
    let mut nodes = 0usize;
    fn walk<'a>(
        index: usize,
        tasks: &[(PlanWanted, Vec<&'a Lesson>)],
        chosen: &mut Vec<&'a Lesson>,
        input: &SolveInput,
        found: &mut Vec<Vec<&'a Lesson>>,
        nodes: &mut usize,
        node_limit: usize,
    ) {
        if *nodes >= node_limit {
            return;
        }
        *nodes += 1;
        if index == tasks.len() {
            found.push(chosen.clone());
            return;
        }
        for lesson in &tasks[index].1 {
            if *nodes >= node_limit {
                return;
            }
            if section_fits(lesson, chosen, input.busy) {
                chosen.push(lesson);
                walk(index + 1, tasks, chosen, input, found, nodes, node_limit);
                chosen.pop();
            }
        }
    }
    walk(0, &tasks, &mut chosen, input, &mut found, &mut nodes, node_limit);
    let mut plans: Vec<Plan> = found
        .into_iter()
        .map(|lessons| {
            let mut plan = plan_score(&lessons.iter().map(|l| (*l).clone()).collect::<Vec<_>>(), input.wanted, input.prefs);
            plan.missing = missing.clone();
            plan
        })
        .collect();
    plans.sort_by(|a, b| a.score.cmp(&b.score).then(a.lessons.cmp(&b.lessons)));
    plans.dedup_by(|a, b| {
        let mut x = a.lessons.clone();
        let mut y = b.lessons.clone();
        x.sort();
        y.sort();
        x == y
    });
    plans.truncate(max_results);
    plans
}

// ------------------------------------------------------------------ 命令层（Task 8）
fn denied() -> Value {
    json!({
        "ok": false,
        "denied": true,
        "error": "选课只对复旦学生开放（服务端没有授权本账号校内能力）。请用复旦邮箱登录 DanLume 账号",
    })
}

fn capable(store: &crate::store::Store) -> bool {
    crate::commerce::has_capability(store, COURSE_SELECTION_CAP)
}

/// 缓存里的数据是不是今天的（`YYYY-MM-DD` 前缀比）
fn is_today(stamp: &str) -> bool {
    let text = stamp.trim();
    // 必须是能解析的「YYYY-MM-DD [HH:MM:SS]」，看不懂的一律当旧数据
    let mut parts = text.splitn(2, ' ');
    let head = parts.next().unwrap_or("");
    if chrono::NaiveDate::parse_from_str(head, "%Y-%m-%d").is_err() {
        return false;
    }
    let rest = parts.next().unwrap_or("");
    if !rest.chars().all(|c| c == ':' || c.is_ascii_digit()) {
        return false;
    }
    head == chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn now_stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn snapshot_meta(snap: &Snapshot, kind: &str) -> Value {
    json!({
        "semester": snap.semester,
        "kind": kind,
        "source": snap.source,
        "fetchedAt": snap.fetched_at,
        "stale": kind == "cache" && !is_today(&snap.fetched_at),
    })
}

/// 班次列表（读缓存；没有就用示例数据）。带本/研线、原始选课条件
pub fn catalog_with(store: &crate::store::Store, dir: &std::path::Path, semester: &str) -> Value {
    if !capable(store) {
        return denied();
    }
    let Some((snap, kind)) = read_snapshot(dir, semester.trim()) else {
        return json!({
            "ok": false,
            "capability": true,
            "error": format!("本地还没有 {semester} 学期的班次数据：点「刷新」抓一次"),
        });
    };
    let mut out = snapshot_meta(&snap, &kind);
    let lessons: Vec<Value> = snap
        .lessons
        .iter()
        .map(|l| {
            let mut v = l.to_value();
            v["route"] = route_for(l).to_value();
            v
        })
        .collect();
    out["ok"] = json!(true);
    out["capability"] = json!(true);
    out["lessons"] = json!(lessons);
    out["unparsed"] = json!(snap.unparsed);
    out
}

fn lesson_by_code<'a>(snap: &'a Snapshot, code: &str) -> Option<&'a Lesson> {
    snap.lessons.iter().find(|l| l.code == code)
}

/// 「我能不能选」（按每门课自己的本/研线判）
pub fn check_with(
    store: &crate::store::Store,
    dir: &std::path::Path,
    semester: &str,
    profile: &Value,
    codes: &[String],
) -> Value {
    if !capable(store) {
        return denied();
    }
    let Some((snap, _kind)) = read_snapshot(dir, semester.trim()) else {
        return json!({ "ok": false, "error": format!("本地还没有 {semester} 学期的班次数据：先在选课页刷新一次") });
    };
    let profile = Profile::from_value(profile);
    let mut items = Vec::new();
    for code in codes {
        let Some(lesson) = lesson_by_code(&snap, code) else {
            items.push(json!({
                "code": code, "level": "maybe", "matchedBranch": Value::Null,
                "reasons": [{ "key": "课序号", "effect": "unknown", "text": format!("这个学期没找到课序号 {code}") }],
            }));
            continue;
        };
        let mut v = check_lesson_for_route(lesson, &profile, route_for(lesson).kind).to_value();
        v["code"] = json!(lesson.code);
        v["route"] = route_for(lesson).to_value();
        items.push(v);
    }
    json!({ "ok": true, "items": items })
}

/// 一组班次之间的冲突；`extra_busy` 可以把个人课表也拉进来一起比
pub fn conflicts_with(
    store: &crate::store::Store,
    dir: &std::path::Path,
    semester: &str,
    codes: &[String],
) -> Value {
    if !capable(store) {
        return denied();
    }
    let Some((snap, _kind)) = read_snapshot(dir, semester.trim()) else {
        return json!({ "ok": false, "error": format!("本地还没有 {semester} 学期的班次数据：先在选课页刷新一次") });
    };
    let picked: Vec<Lesson> = codes
        .iter()
        .filter_map(|code| lesson_by_code(&snap, code).cloned())
        .collect();
    let items: Vec<Value> = conflicts(&picked).iter().map(|c| c.to_value()).collect();
    json!({ "ok": true, "items": items })
}

/// 自动排课
pub fn plan_with(
    store: &crate::store::Store,
    dir: &std::path::Path,
    semester: &str,
    profile: &Value,
    wanted: &Value,
    busy: &Value,
    prefs: &Value,
) -> Value {
    if !capable(store) {
        return denied();
    }
    let Some((snap, _kind)) = read_snapshot(dir, semester.trim()) else {
        return json!({ "ok": false, "error": format!("本地还没有 {semester} 学期的班次数据：先在选课页刷新一次") });
    };
    let wanted: Vec<PlanWanted> = wanted
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| PlanWanted {
                    course_code: r.get("course_code").or_else(|| r.get("courseCode")).and_then(|x| x.as_str()).unwrap_or_default().trim().to_string(),
                    teacher: r.get("teacher").and_then(|x| x.as_str()).unwrap_or_default().trim().to_string(),
                    required: r.get("required").and_then(|x| x.as_bool()).unwrap_or(true),
                })
                .filter(|w| !w.course_code.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let busy: Vec<Block> = busy
        .as_array()
        .map(|rows| rows.iter().filter_map(block_from_value).collect())
        .unwrap_or_default();
    let profile = Profile::from_value(profile);
    let prefs = Prefs::from_value(prefs);
    let input = SolveInput { lessons: &snap.lessons, profile: &profile, wanted: &wanted, busy: &busy, prefs: &prefs };
    let plans: Vec<Value> = solve_plan(&input).iter().map(|p| p.to_value()).collect();
    let why: Vec<Value> = why_no_plan(&input).iter().map(|r| r.to_value()).collect();
    json!({ "ok": true, "plans": plans, "reasons": why })
}

/// 把选中的班次写进日历（复用教务课表的导入逻辑）
pub fn import_with(
    store: &crate::store::Store,
    dir: &std::path::Path,
    semester: &str,
    codes: &[String],
    term_start: &str,
) -> Value {
    if !capable(store) {
        return denied();
    }
    let Some((snap, _kind)) = read_snapshot(dir, semester.trim()) else {
        return json!({ "ok": false, "error": format!("本地还没有 {semester} 学期的班次数据：先在选课页刷新一次") });
    };
    let mut slots: Vec<crate::timetable_remote::Slot> = Vec::new();
    for code in codes {
        let Some(lesson) = lesson_by_code(&snap, code) else {
            return json!({ "ok": false, "error": format!("没找到课序号 {code}") });
        };
        let title = if lesson.name.trim().is_empty() { lesson.course_code.clone() } else { lesson.name.clone() };
        for block in &lesson.blocks {
            slots.push(crate::timetable_remote::Slot {
                weekday: block.weekday as i64,
                start_unit: block.start_unit as i64,
                end_unit: block.end_unit as i64,
                weeks: block.weeks.iter().map(|w| *w as i64).collect(),
                title: title.clone(),
                room: block.room.clone(),
                teachers: lesson.teachers.join("、"),
            });
        }
    }
    let saved = store.setting("term_start_auto").unwrap_or_default();
    let monday = crate::timetable_remote::resolve_term_start(term_start, "", &saved);
    match crate::timetable_remote::import_slots(store, &slots, &monday) {
        Ok((added, skipped)) => json!({
            "ok": true, "added": added, "skipped": skipped,
            "term_start": monday, "semester": snap.semester,
        }),
        Err(err) => json!({ "ok": false, "error": err }),
    }
}

/// 抓一次全量班次 → 存快照。抓取本身用闭包注入，方便单测；生产流程见 `fetch_live`
pub fn fetch_with(
    store: &crate::store::Store,
    dir: &std::path::Path,
    semester: &str,
    fetch: impl FnOnce(&str) -> Result<Vec<Lesson>, String>,
) -> Value {
    if !capable(store) {
        return denied();
    }
    let semester = semester.trim().to_string();
    let started = now_stamp();
    match fetch(&semester) {
        Ok(raw) if raw.is_empty() => match read_snapshot(dir, &semester) {
            Some((snap, kind)) => {
                let mut out = snapshot_meta(&snap, &kind);
                out["ok"] = json!(true);
                out["attemptFailed"] = json!(true);
                out["warning"] = json!("班次接口返回了空列表，先显示上一次的数据");
                out["count"] = json!(snap.lessons.len());
                out
            }
            None => json!({ "ok": false, "error": "班次接口返回了空列表（学期号对吗？）" }),
        },
        Ok(raw) => {
            let snap = merge_fetched(&semester, &started, &raw);
            let mut out = snapshot_meta(&snap, "live");
            match save_snapshot(dir, &snap) {
                Ok(()) => {}
                Err(err) => out["warning"] = json!(format!("数据抓到了，但没存进本地：{err}")),
            }
            let _ = store.set_setting("course_last_semester", &semester);
            out["ok"] = json!(true);
            out["count"] = json!(snap.lessons.len());
            out["unparsed"] = json!(snap.unparsed);
            out
        }
        Err(err) => match read_snapshot(dir, &semester) {
            Some((snap, kind)) => {
                let mut out = snapshot_meta(&snap, &kind);
                out["ok"] = json!(true);
                out["attemptFailed"] = json!(true);
                out["warning"] = json!(format!("这次抓取失败：{err}（先显示上一次的数据）"));
                out["count"] = json!(snap.lessons.len());
                out
            }
            None => json!({ "ok": false, "error": err }),
        },
    }
}

/// 认学期号：留空的话（a）先看公开的 lesson-search 页面里 selected 的学期（不需要登录态），
/// （b）落一次课表页从落地地址里认（需要会话）。
pub fn resolve_semester(store: &crate::store::Store, given: &str) -> Result<String, String> {
    let text = given.trim();
    if crate::timetable_remote::is_numeric_semester(text) {
        return Ok(text.to_string());
    }
    // (a) 公开路径：lesson-search 页面里 <option selected value="527">2026-2027学年1学期</option>
    if let Ok(resp) = http_agent(crate::timetable_remote::LESSON_SEARCH, store)
        .get(crate::timetable_remote::LESSON_SEARCH)
        .call()
    {
        if let Ok(page) = resp.into_string() {
            if let Some(found) = selected_semester_from_page(&page) {
                return Ok(found);
            }
        }
    }
    // (b) 带会话路径
    let (final_url, _jar) = crate::uis::visit_with_session(store, crate::timetable_remote::COURSE_TABLE)?;
    crate::timetable_remote::sniff_semester(&final_url).ok_or_else(|| {
        format!("认不出学期号：可以在选课页手填（教务 URL 里的 semester/<数字>）。当前落地地址：{final_url}")
    })
}

/// 从 lesson-search 页面 HTML 里取「当前学期」：带 `selected` 的 `<option value="数字">学年N学期`。
fn selected_semester_from_page(html: &str) -> Option<String> {
    for chunk in html.split("<option").skip(1) {
        if !chunk.contains("selected") {
            continue;
        }
        let Some(v) = chunk.find("value=\"") else { continue };
        let after = &chunk[v + 7..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    None
}

fn http_agent(url: &str, store: &crate::store::Store) -> ureq::Agent {
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
              (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
    crate::net::with_proxy(
        ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(30))
            .redirects(5)
            .user_agent(ua),
        store,
        url,
    )
    .build()
}

/// 生产抓取。
///
/// 2026-12-14 实测：全校开课查询（`lesson-search` 的列表页与 `/semester/{sem}/search/{sem}` JSON）
/// **不带登录态也能返回 200**（529 = 2026-2027 学年 2 学期、3816 条）。所以这里先不带 cookie 直接打
/// 班次接口；只有失败（或返回的不是 JSON，比如被要求登录）才退回原来的「带会话换票再抓」路径。
pub fn fetch_live(store: &crate::store::Store, semester: &str) -> Result<Vec<Lesson>, String> {
    let semester = resolve_semester(store, semester)?;
    let url = crate::timetable_remote::LESSON_SEARCH_API.replace("{sem}", &semester);
    // ① 公开路径：不带 cookie
    if let Ok(response) = http_agent(&url, store)
        .get(&url)
        .set("Accept", "application/json")
        .call()
    {
        if let Ok(body) = response.into_string() {
            if let Ok(lessons) = parse_lesson_search(&body) {
                if !lessons.is_empty() {
                    return Ok(lessons);
                }
            }
        }
    }
    // ② 退回带会话路径
    let (final_url, jar) = crate::uis::visit_with_session(store, crate::timetable_remote::LESSON_SEARCH)?;
    if final_url.contains("id.fudan.edu.cn") {
        return Err(format!(
            "会话对教务无效（被重定向到统一身份认证）：先在设置里「打开登录窗口」登录一次，再点「抓取会话」。当前落地地址：{final_url}"
        ));
    }
    let response = http_agent(&url, store)
        .get(&url)
        .set("Cookie", &jar.to_header_for_url(&url))
        .set("Accept", "application/json")
        .call()
        .map_err(|err| format!("请求全量班次失败：{err}"))?;
    let body = response
        .into_string()
        .map_err(|err| format!("班次内容读不出来：{err}"))?;
    parse_lesson_search(&body)
}

/// 应用里取本机数据目录
pub fn data_dir() -> std::path::PathBuf {
    crate::paths::data_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::*;

    /// 真联网：会话过期（真实库副本的 uis_session 已失效）时 fetch_live("529") 仍能取到下学期班次。
    /// cargo test --lib -- --ignored --nocapture --test-threads=1 fetch_live_real_529_without_session
    #[test]
    #[ignore]
    fn fetch_live_real_529_without_session() {
        let store = crate::testdata::real_store("course_selection_public_529");
        let lessons = fetch_live(&store, "529").expect("下学期 529 应能无登录态取到");
        println!("[public] fetch_live(529) → {} 条", lessons.len());
        assert!(lessons.len() > 1000, "529 应有大量班次（实测 3000 条/页）");
    }

    #[test]
    fn seed_snapshot_loads_with_all_lessons() {
        let v: Value = serde_json::from_str(SEED_SNAPSHOT).expect("种子必须是合法 JSON");
        assert_eq!(v["semester"], "529");
        assert_eq!(v["source"], "seed");
        assert_eq!(v["lessons"].as_array().unwrap().len(), 180);
        let one = &v["lessons"][0];
        assert!(one["code"].as_str().unwrap().contains('.'), "课序号形如 MATH10027.14");
        assert_eq!(one["courseCode"], "AIE310006", "种子按课程代码排序");
    }

    #[test]
    fn profile_round_trips_and_tolerates_numbers() {
        let p = Profile::from_value(&json!({
            "grade": 2026, "dept": " 计算与智能创新学院 ", "gender": "女"
        }));
        assert_eq!(p.grade, "2026");
        assert_eq!(p.dept, "计算与智能创新学院");
        assert_eq!(p.gender, "女");
        assert_eq!(p.major, "");
        assert_eq!(Profile::from_value(&p.to_value()), p);
    }

    #[test]
    fn parses_plain_and_multi_block_times() {
        let p = parse_time_text("1~16周 星期三 3~5节 张巍; 1~16周 星期五 3~5节 张巍");
        assert_eq!(p.blocks.len(), 2);
        assert_eq!(
            (p.blocks[0].weekday, p.blocks[0].start_unit, p.blocks[0].end_unit),
            (3, 3, 5)
        );
        assert_eq!(p.blocks[0].weeks, (1..=16).collect::<Vec<u8>>());
        assert_eq!(p.blocks[1].weekday, 5);
        assert_eq!(p.teachers, vec!["张巍".to_string()]);
        assert!(p.unparsed.is_empty(), "{:?}", p.unparsed);
    }

    #[test]
    fn parses_odd_even_week_markers() {
        let p = parse_time_text("1~15(单)周 星期五 6~7节 周雅倩; 2~16(双)周 星期五 6~7节 周雅倩");
        assert_eq!(p.blocks[0].weeks, vec![1, 3, 5, 7, 9, 11, 13, 15]);
        assert_eq!(p.blocks[1].weeks, vec![2, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(p.teachers, vec!["周雅倩".to_string()]);
    }

    #[test]
    fn parses_parity_markers_on_range_ends() {
        // 区间端点也可以带单双标记
        let p = parse_time_text("1(单)~15(单)周 星期三 3~4节 甲");
        assert_eq!(p.blocks[0].weeks, vec![1, 3, 5, 7, 9, 11, 13, 15]);
    }

    #[test]
    fn parses_comma_week_ranges_and_half_term_teachers() {
        let p = parse_time_text("6~10周 星期一 11~13节 张帆; 1~5,11~16周 星期一 11~13节 陈平");
        assert_eq!(p.blocks[0].weeks, vec![6, 7, 8, 9, 10]);
        assert_eq!(
            p.blocks[1].weeks,
            vec![1, 2, 3, 4, 5, 11, 12, 13, 14, 15, 16]
        );
        assert_eq!(
            p.teachers,
            vec!["张帆".to_string(), "陈平".to_string()],
            "两位老师都保留，去掉重复"
        );
    }

    #[test]
    fn unparsed_blocks_are_reported_not_dropped() {
        let p = parse_time_text("1~16周 星期三 3~5节 张巍; 时间待定 张巍");
        assert_eq!(p.blocks.len(), 1);
        assert_eq!(p.unparsed, vec!["时间待定 张巍".to_string()]);
        assert!(parse_time_text("").unparsed.is_empty() && parse_time_text("").blocks.is_empty());
        assert_eq!(
            parse_time_text("1~16周 星期日 11~13节 谢纳庆").blocks[0].weekday,
            7
        );
        // 单节写法
        let single = parse_time_text("1~16周 星期二 3节 甲");
        assert_eq!((single.blocks[0].start_unit, single.blocks[0].end_unit), (3, 3));
    }

    /// 用 Rust 解析器回填种子（一次性）：`cargo test regen_seed_file -- --ignored --test-threads=1`
    #[test]
    #[ignore]
    fn regen_seed_file() {
        let mut v: Value = serde_json::from_str(SEED_SNAPSHOT).unwrap();
        for one in v["lessons"].as_array_mut().unwrap() {
            let texts: Vec<String> = one["unparsed"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let mut blocks = Vec::new();
            let mut teachers: Vec<String> = one["teachers"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let mut bad = Vec::new();
            for text in &texts {
                let p = parse_time_text(text);
                blocks.extend(p.blocks);
                for t in p.teachers {
                    if !teachers.contains(&t) {
                        teachers.push(t);
                    }
                }
                bad.extend(p.unparsed);
            }
            one["blocks"] = Value::Array(blocks.iter().map(|b| b.to_value()).collect());
            one["teachers"] = Value::Array(teachers.iter().map(|t| Value::String(t.clone())).collect());
            one["unparsed"] = Value::Array(bad.iter().map(|t| Value::String(t.clone())).collect());
        }
        let text = serde_json::to_string_pretty(&v).unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("course_seed_529.json");
        std::fs::write(&path, text + "\n").expect("写种子失败");
    }

    #[test]
    fn lesson_round_trips_through_json() {
        let l = Lesson {
            code: "MATH10027.14".into(),
            course_code: "MATH10027".into(),
            credits: Some(6.0),
            teachers: vec!["张巍".into()],
            sel: "适用业务类型：本研融通".into(),
            blocks: vec![Block { weeks: vec![1, 2], weekday: 3, start_unit: 3, end_unit: 5, room: "H3101".into() }],
            ..Default::default()
        };
        assert_eq!(Lesson::from_value(&l.to_value()), l);
        let v = l.to_value();
        assert_eq!(v["courseCode"], "MATH10027", "对外 JSON 统一驼峰");
        assert_eq!(v["blocks"][0]["startUnit"], 3);
    }

    // ---------------------------------------------------------------- 选课条件（Task 3）
    fn lesson_with(sel: &str) -> Lesson {
        Lesson { code: "X.01".into(), sel: sel.into(), ..Default::default() }
    }
    fn p(grade: &str, dept: &str, major: &str) -> Profile {
        Profile { grade: grade.into(), dept: dept.into(), major: major.into(), ..Default::default() }
    }

    #[test]
    fn grade_include_is_priority_not_ban() {
        let l = lesson_with("适用业务类型：本研融通 年级包含：2025,2026 院系包含：物理学系,法学院");
        assert_eq!(check_lesson(&l, &p("2025", "法学院", "法学")).level, "ok");
        let l2 = lesson_with("适用业务类型：本研融通 年级包含：2025 院系包含：法学院");
        let v2 = check_lesson(&l2, &p("2026", "法学院", "法学"));
        assert_eq!(v2.level, "maybe", "年级不优先但院系过了：不是禁止，但第一轮不一定排得上：{:?}", v2.reasons);
        assert!(v2.reasons.iter().any(|r| r.effect == "priority"), "{:?}", v2.reasons);
    }

    #[test]
    fn grade_exclude_is_a_ban() {
        let l = lesson_with("适用业务类型：本研融通 年级不包含：2026 院系包含：法学院");
        assert_eq!(check_lesson(&l, &p("2026", "法学院", "法学")).level, "no");
    }

    #[test]
    fn only_grade_branches_make_it_a_priority_not_a_ban() {
        // 用户 2026-12-01：只有「年级包含：2025」的课，2026 级定为「能选」——
        // 年级包含不是禁止（手册 + spec 的铁律）；但仍要提示第一轮不优先
        let l = lesson_with("适用业务类型：本研融通 年级包含：2025");
        let v = check_lesson(&l, &p("2026", "", ""));
        assert_eq!(v.level, "maybe", "有优先提示时最多「可能能选」：{:?}", v.reasons);
        assert!(v.reasons.iter().any(|r| r.effect == "priority"), "{:?}", v.reasons);
        let hit = check_lesson(&lesson_with("适用业务类型：本研融通 年级包含：2025"), &p("2025", "", ""));
        assert_eq!(hit.level, "ok");
    }

    #[test]
    fn branches_are_or_and_conditions_are_and() {
        let l = lesson_with(
            "适用业务类型：本研融通 院系包含：相辉学堂 适用业务类型：本研融通 年级包含：2026 专业包含：人工智能",
        );
        assert_eq!(check_lesson(&l, &p("2026", "计算与智能创新学院", "人工智能")).level, "ok");
        assert_eq!(check_lesson(&l, &p("2026", "计算与智能创新学院", "物理学")).level, "no");
        assert_eq!(check_lesson(&l, &p("2026", "相辉学堂", "任意")).level, "ok");
    }

    #[test]
    fn major_prefix_counts_as_match() {
        let l = lesson_with("适用业务类型：本研融通 专业包含：人工智能,人工智能(计算与智能领军人才班)");
        assert_eq!(
            check_lesson(&l, &p("2026", "", "人工智能(计算与智能领军人才班)(香农计划)")).level,
            "ok"
        );
    }

    #[test]
    fn unknown_fields_downgrade_to_maybe() {
        let l = lesson_with("适用业务类型：本研融通 学生类别包含：普通本科生 是否学历生包含：学历生");
        let v = check_lesson(&l, &Profile::default());
        assert_eq!(v.level, "maybe");
        assert!(v.reasons.iter().any(|r| r.effect == "unknown" && r.key == "学生类别包含"));
        let v2 = check_lesson(&l, &Profile { category: "普通本科生".into(), degree_student: "学历生".into(), ..Default::default() });
        assert_eq!(v2.level, "ok");
        let v3 = check_lesson(&l, &Profile { category: "留学生".into(), degree_student: "学历生".into(), ..Default::default() });
        assert_eq!(v3.level, "no");
    }

    #[test]
    fn empty_sel_is_unrestricted_and_gender_exclude_works() {
        assert_eq!(check_lesson(&lesson_with(""), &Profile::default()).level, "ok");
        let l = lesson_with("适用业务类型：本研融通 性别包含：女");
        assert_eq!(check_lesson(&l, &Profile { gender: "男".into(), ..Default::default() }).level, "no");
        assert_eq!(check_lesson(&l, &Profile { gender: "女".into(), ..Default::default() }).level, "ok");
        let l = lesson_with("适用业务类型：本研融通 性别不包含：男");
        assert_eq!(check_lesson(&l, &Profile { gender: "男".into(), ..Default::default() }).level, "no");
    }

    #[test]
    fn parse_sel_reads_branches_and_conditions() {
        let bs = parse_sel("适用业务类型：本研融通 年级包含：2026 院系包含：经济学院 适用业务类型：研究生 学历层次包含：硕士");
        assert_eq!(bs.len(), 2);
        assert_eq!(bs[0].biz_type, "本研融通");
        assert_eq!(bs[0].conds[0].key, "年级包含");
        assert_eq!(bs[0].conds[1].key, "院系包含");
        assert_eq!(bs[0].conds[1].values, vec!["经济学院"]);
        assert_eq!(bs[1].conds[0].values, vec!["硕士"]);
        assert!(parse_sel("").is_empty());
    }

    #[test]
    fn pg_only_sections_are_not_for_undergraduates() {
        let l = lesson_with("适用业务类型：本研融通 年级包含：2026 学生类别包含：留学生 院系包含：经济学院 适用业务类型：研究生 学历层次包含：硕士");
        // 研究生线：选择「硕士」后只剩研究生段；年级/院系没填 → unknown → maybe
        let pg = check_lesson_branch(&l, &Profile { category: "留学生".into(), level: "硕士".into(), ..Default::default() }, &parse_sel(&l.sel)[1]);
        assert_eq!(pg.map(|v| v.level).as_deref(), Some("ok"), "硕士 + 留学生都对上，只差没填的年级/院系");
        // 填全了的本科生：本科段（年级 2026 是优先级）+ 研究生段不适用 → 本科段放行
        let ug = check_lesson_for_route(&l, &Profile {
            grade: "2026".into(), dept: "经济学院".into(), category: "留学生".into(), level: "本科".into(), ..Default::default()
        }, RouteKind::Ug);
        assert_eq!(ug.level, "ok", "{:?}", ug.reasons);
        // 没有任何适用的段 → no
        let pg_only = lesson_with("适用业务类型：研究生 学历层次包含：硕士");
        let v = check_lesson_for_route(&pg_only, &Profile { level: "本科".into(), ..Default::default() }, RouteKind::Ug);
        assert_eq!(v.level, "no", "{:?}", v.reasons);
        assert!(v.reasons.iter().any(|r| r.text.contains("研究生")), "{:?}", v.reasons);
    }

    // ---------------------------------------------------------------- 冲突（Task 4）
    fn lesson(code: &str, blocks: Vec<Block>) -> Lesson {
        Lesson { code: code.into(), course_code: code.split('.').next().unwrap_or("").into(), blocks, ..Default::default() }
    }
    fn b(weeks: Vec<u8>, wd: u8, s: u8, e: u8) -> Block {
        Block { weeks, weekday: wd, start_unit: s, end_unit: e, room: String::new() }
    }

    #[test]
    fn overlapping_units_on_same_day_conflict() {
        let a = lesson("A.01", vec![b((1..=16).collect(), 3, 3, 5)]);
        let bb = lesson("B.01", vec![b((1..=16).collect(), 3, 5, 6)]);
        let out = conflicts(&[a.clone(), bb]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].start_unit, 5);
        assert_eq!(out[0].weeks, (1..=16).collect::<Vec<u8>>());
    }

    #[test]
    fn adjacent_or_other_day_do_not_conflict() {
        let a = lesson("A.01", vec![b(vec![1, 2, 3], 3, 3, 4)]);
        let bb = lesson("B.01", vec![b(vec![1, 2, 3], 3, 5, 6), b(vec![1, 2, 3], 4, 3, 4)]);
        assert!(conflicts(&[a, bb]).is_empty());
    }

    #[test]
    fn half_term_switch_does_not_conflict() {
        let a = lesson("A.01", vec![b((6..=10).collect(), 1, 11, 13)]);
        let bb = lesson("B.01", vec![b(vec![1, 2, 3, 4, 5, 11, 12, 13, 14, 15, 16], 1, 11, 13)]);
        assert!(conflicts(&[a.clone(), bb]).is_empty());
        let c = lesson("C.01", vec![b(vec![10, 11], 1, 12, 13)]);
        let out = conflicts(&[a, c]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].weeks, vec![10]);
    }

    #[test]
    fn odd_even_sharing_a_unit_only_clash_on_shared_weeks() {
        let a = lesson("A.01", vec![b(vec![1, 3, 5, 7, 9, 11, 13, 15], 5, 6, 7)]);
        let bb = lesson("B.01", vec![b(vec![2, 4, 6, 8, 10, 12, 14, 16], 5, 6, 7)]);
        assert!(conflicts(&[a, bb]).is_empty());
    }

    #[test]
    fn same_lesson_blocks_are_not_compared() {
        let a = lesson("A.01", vec![b(vec![1, 2], 1, 1, 2), b(vec![1, 2], 1, 1, 2)]);
        assert!(conflicts(&[a]).is_empty());
    }

    // ---------------------------------------------------------------- 快照（Task 5）
    fn tmp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("danlume-course-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn live_snapshot(semester: &str) -> Snapshot {
        Snapshot {
            semester: semester.into(),
            fetched_at: "2026-12-01 10:00:00".into(),
            source: "live".into(),
            lessons: vec![Lesson {
                code: "MATH10027.14".into(),
                course_code: "MATH10027".into(),
                blocks: vec![b((1..=16).collect(), 3, 3, 5)],
                ..Default::default()
            }],
            unparsed: vec![],
        }
    }

    #[test]
    fn snapshot_round_trips_and_marks_cache() {
        let dir = tmp_dir("roundtrip");
        save_snapshot(&dir, &live_snapshot("529")).unwrap();
        let (back, kind) = read_snapshot(&dir, "529").expect("应读到缓存");
        assert_eq!(kind, "cache");
        assert_eq!(back.fetched_at, "2026-12-01 10:00:00");
        assert_eq!(back.lessons[0].code, "MATH10027.14");
        assert_eq!(back.lessons[0].blocks[0].weeks.len(), 16);
        assert_eq!(read_snapshot(&dir, "527"), None, "别的学期不能拿 529 的缓存顶上");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_fetch_is_marked_stale() {
        let dir = tmp_dir("stale");
        let mut snap = live_snapshot("529");
        snap.fetched_at = "2026-11-26 10:00:00".into();
        save_snapshot(&dir, &snap).unwrap();
        let (back, _) = read_snapshot(&dir, "529").unwrap();
        assert_eq!(back.fetched_at, "2026-11-26 10:00:00", "抓取时间要保留给页面提示「这是旧数据」");
        assert_eq!(back.source, "live");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn falls_back_to_seed_only_for_seed_semester() {
        let dir = tmp_dir("seed");
        let (snap, kind) = read_snapshot(&dir, "529").expect("529 应有种子");
        assert_eq!(kind, "seed");
        assert_eq!(snap.source, "seed");
        assert_eq!(snap.fetched_at, "", "示例数据没有抓取时间");
        assert!(read_snapshot(&dir, "527").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_or_mismatched_file_is_ignored() {
        let dir = tmp_dir("corrupt");
        let path = snapshot_path(&dir, "529");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not json").unwrap();
        let (_, kind) = read_snapshot(&dir, "529").expect("坏文件应退回种子");
        assert_eq!(kind, "seed");
        // 文件里学期号对不上（有人手动拷错了）也退回种子
        save_snapshot(&dir, &live_snapshot("527")).unwrap();
        let path = snapshot_path(&dir, "529");
        std::fs::copy(snapshot_path(&dir, "527"), &path).unwrap();
        let (_, kind) = read_snapshot(&dir, "529").expect("学期不符也要退回种子");
        assert_eq!(kind, "seed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_path_cannot_escape_directory() {
        let dir = tmp_dir("escape");
        let path = snapshot_path(&dir, "../../evil");
        assert!(path.starts_with(&dir), "{:?}", path);
        assert!(path.to_string_lossy().ends_with("evil.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------------------------------------------------------- 接口解析 / 归线（Task 6）
    #[test]
    fn parses_manual_shape_lesson_search() {
        let body = r#"{"data":[{"code":"MATH10027.14","id":1059012,
          "course":{"code":"MATH10027","nameZh":"微积分AII","credits":6},
          "teacherAssignmentList":[{"person":{"nameZh":"张巍"}}],
          "scheduleText":{"dateTimePlacePersonText":{"textZh":"1~16周 星期三 3~5节 张巍; 1~16周 星期五 3~5节 张巍"}},
          "examMode":{"nameZh":"闭卷"},"stdCount":27,"limitCount":150,
          "selectionLimit":"<div>适用业务类型：本研融通 &nbsp;&nbsp;年级包含：2026 院系包含：计算与智能创新学院</div>"},
          {"noCode":true}]}"#;
        let out = parse_lesson_search(body).expect("应能解析");
        assert_eq!(out.len(), 1, "没有课序号的记录跳过");
        let l = &out[0];
        assert_eq!(l.code, "MATH10027.14");
        assert_eq!(l.lesson_id, "1059012");
        assert_eq!(l.course_code, "MATH10027");
        assert_eq!(l.name, "微积分AII");
        assert_eq!(l.credits, Some(6.0));
        assert_eq!(l.teachers, vec!["张巍".to_string()], "老师不重复");
        assert_eq!((l.std_count, l.limit_count), (Some(27), Some(150)));
        assert_eq!(l.blocks.len(), 2);
        assert!(!l.sel.contains("&nbsp;") && !l.sel.contains('<'), "HTML 要清掉：{}", l.sel);
        assert_eq!(l.sel, "适用业务类型：本研融通 年级包含：2026 院系包含：计算与智能创新学院");
    }

    #[test]
    fn parse_lesson_search_rejects_html_and_probes_nested_wrapper() {
        assert!(parse_lesson_search("<html><body>请先登录</body></html>").is_err());
        assert!(parse_lesson_search(r#"{"ok":true}"#).is_err(), "没有数组 → 报错，不要假装成功");
        let body = r#"{"result":{"records":[{"code":"A.01","courseName":"甲"}]}}"#;
        let out = parse_lesson_search(body).expect("应能钻到 result.records");
        assert_eq!(out[0].name, "甲");
        assert_eq!(out[0].course_code, "A", "没有课程代码时从课序号推");
    }

    /// 真实教务响应顶层还有 `_sorts_: []` / `_page_` 同级字段；serde_json 的 Map 是 BTreeMap，
    /// 字典序里 `_sorts_` 排在 `data` 前面 —— 曾因此把 3000 条班次解析成 0 条。
    #[test]
    fn parse_lesson_search_skips_empty_top_level_arrays() {
        let body = r#"{"data":[{"code":"GEEC10388.01","nameZh":null,"course":{"code":"GEEC10388","nameZh":"大学生生涯规划与发展"},"scheduleText":{"dateTimePlacePersonText":{"textZh":"1周 星期一 1~2节 H1101 张三"}},"limitCount":30,"stdCount":23,"teacherAssignmentList":[{"role":"MAJOR","person":{"nameZh":"张三"}}]}],"_page_":{"totalRows":3816},"_sorts_":[]}"#;
        let out = parse_lesson_search(body).expect("应跳过空的 _sorts_ 数组拿到 data");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].code, "GEEC10388.01");
        assert_eq!(out[0].name, "大学生生涯规划与发展");
    }

    #[test]
    fn selected_semester_is_read_from_lesson_search_page() {
        let html = r#"<select name="semesterAssoc">
            <option name="semesterAssoc" value="529">2026-2027学年2学期</option>
            <option name="semesterAssoc" selected="selected" value="527">2026-2027学年1学期</option>
        </select>"#;
        assert_eq!(selected_semester_from_page(html).as_deref(), Some("527"));
        assert_eq!(selected_semester_from_page("<html>no options</html>"), None);
    }

    #[test]
    fn routes_by_business_type() {
        let l = Lesson { sel: "适用业务类型：本研融通 院系包含：X".into(), ..Default::default() };
        assert!(matches!(route_for(&l).kind, RouteKind::Ug));
        let l = Lesson { sel: "适用业务类型：研究生 学历层次包含：硕士".into(), ..Default::default() };
        assert!(matches!(route_for(&l).kind, RouteKind::Pg));
        let mixed = Lesson {
            sel: "适用业务类型：本研融通 院系包含：X 适用业务类型：研究生 学历层次包含：硕士".into(),
            ..Default::default()
        };
        assert!(matches!(route_for(&mixed).kind, RouteKind::Ug), "混合段归本科");
        let r = route_for(&Lesson::default());
        assert!(matches!(r.kind, RouteKind::Ug));
        assert!(r.reason.contains("无选课条件"));
        let odd = Lesson { sel: "适用业务类型：暑期课程 院系包含：X".into(), ..Default::default() };
        assert!(route_for(&odd).reason.contains("未识别"), "{}", route_for(&odd).reason);
    }

    #[test]
    fn merge_fetched_keeps_every_lesson_and_marks_live() {
        let raw = vec![
            Lesson { code: "B.02".into(), course_code: "B".into(), ..Default::default() },
            Lesson { code: "A.02".into(), course_code: "A".into(), ..Default::default() },
            Lesson { code: "A.01".into(), course_code: "A".into(), ..Default::default() },
        ];
        let snap = merge_fetched("529", "2026-12-01 10:00:00", &raw);
        assert_eq!(snap.source, "live");
        assert_eq!(snap.semester, "529");
        assert_eq!(
            snap.lessons.iter().map(|l| l.code.as_str()).collect::<Vec<_>>(),
            vec!["A.01", "A.02", "B.02"]
        );
        assert_eq!(snap.lessons[0].lesson_id, "A.01", "空 lessonId 用课序号补");
    }

    // ---------------------------------------------------------------- 求解（Task 7）
    fn L(code: &str, course: &str, teacher: &str, blocks: Vec<Block>) -> Lesson {
        Lesson { code: code.into(), course_code: course.into(), teachers: vec![teacher.into()], blocks, ..Default::default() }
    }
    fn want(course: &str, teacher: &str) -> PlanWanted {
        PlanWanted { course_code: course.into(), teacher: teacher.into(), required: true }
    }
    fn prefs() -> Prefs {
        Prefs::default()
    }

    #[test]
    fn single_section_course_is_placed() {
        let ls = vec![L("A.01", "A", "甲", vec![b((1..=16).collect(), 2, 3, 4)])];
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", "")], busy: &[], prefs: &prefs() });
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].lessons, vec!["A.01".to_string()]);
        assert_eq!(out[0].conflicts, 0);
    }

    #[test]
    fn conflicting_sections_are_pruned() {
        let ls = vec![
            L("A.01", "A", "甲", vec![b((1..=16).collect(), 2, 3, 4)]),
            L("B.01", "B", "乙", vec![b((1..=16).collect(), 2, 4, 5)]),
            L("B.02", "B", "丙", vec![b((1..=16).collect(), 4, 3, 4)]),
        ];
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", ""), want("B", "")], busy: &[], prefs: &prefs() });
        assert!(!out.is_empty());
        assert!(out.iter().all(|p| p.conflicts == 0));
        assert!(out.iter().all(|p| p.lessons.contains(&"B.02".to_string())), "B.01 与 A.01 冲突：{:?}", out);
    }

    #[test]
    fn required_course_without_sections_produces_nothing() {
        let ls = vec![L("A.01", "A", "甲", vec![b(vec![1], 2, 3, 4)])];
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", ""), want("C", "")], busy: &[], prefs: &prefs() });
        assert!(out.is_empty());
        let opt = PlanWanted { course_code: "C".into(), teacher: String::new(), required: false };
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", ""), opt], busy: &[], prefs: &prefs() });
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].missing, vec!["C".to_string()]);
    }

    #[test]
    fn teacher_preference_and_busy_blocks_are_respected() {
        let ls = vec![
            L("A.01", "A", "甲", vec![b((1..=16).collect(), 2, 3, 4)]),
            L("A.02", "A", "乙", vec![b((1..=16).collect(), 5, 3, 4)]),
        ];
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", "乙")], busy: &[], prefs: &prefs() });
        assert_eq!(out[0].lessons, vec!["A.02".to_string()]);
        let busy = vec![b((1..=16).collect(), 5, 3, 4)];
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", "乙")], busy: &busy, prefs: &prefs() });
        assert!(out.is_empty(), "指定老师的班次和已有课冲突 → 无解");
    }

    #[test]
    fn ineligible_sections_are_not_candidates() {
        let mut a = L("A.01", "A", "甲", vec![b((1..=16).collect(), 2, 3, 4)]);
        a.sel = "适用业务类型：本研融通 年级不包含：2026".into();
        let ls = vec![a, L("A.02", "A", "乙", vec![b((1..=16).collect(), 5, 3, 4)])];
        let prof = Profile { grade: "2026".into(), ..Default::default() };
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &prof, wanted: &[want("A", "")], busy: &[], prefs: &prefs() });
        assert_eq!(out[0].lessons, vec!["A.02".to_string()]);
    }

    #[test]
    fn morning_preference_changes_ranking() {
        let ls = vec![
            L("A.01", "A", "甲", vec![b((1..=16).collect(), 2, 1, 2)]),
            L("A.02", "A", "乙", vec![b((1..=16).collect(), 4, 6, 7)]),
        ];
        let avoid = Prefs { avoid_morning: true, ..Prefs::default() };
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", "")], busy: &[], prefs: &avoid });
        assert_eq!(out[0].lessons, vec!["A.02".to_string()]);
        assert_eq!(out[0].morning, 0);
    }

    #[test]
    fn minimize_gaps_prefers_compact_days() {
        // A 候选：上午连着的两段；B 候选：上午一段 + 下午一段（中间空 3 节）
        let ls = vec![
            L("A.01", "A", "甲", vec![b((1..=16).collect(), 3, 1, 2)]),
            L("B.01", "B", "乙", vec![b((1..=16).collect(), 3, 3, 4)]),
            L("B.02", "B", "丙", vec![b((1..=16).collect(), 3, 8, 9)]),
        ];
        let compact = Prefs { minimize_gaps: true, ..Prefs::default() };
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &[want("A", ""), want("B", "")], busy: &[], prefs: &compact });
        assert_eq!(out[0].lessons, vec!["A.01".to_string(), "B.01".to_string()]);
        assert_eq!(out[0].gaps, 0);
    }

    #[test]
    fn solver_respects_node_limit() {
        // 8 门课 × 4 个候选 = 65536 种组合；节点上限压到 16 也必须返回（不卡死）
        let mut ls = Vec::new();
        for c in 0..8 {
            for s in 0..4 {
                ls.push(L(&format!("C{c}.0{s}"), &format!("C{c}"), "x", vec![b((1..=16).collect(), 1 + s, 1 + c as u8, 1 + c as u8)]));
            }
        }
        let wanted: Vec<PlanWanted> = (0..8).map(|c| want(&format!("C{c}"), "")).collect();
        let limited = Prefs { node_limit: 16, ..Prefs::default() };
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &Profile::default(), wanted: &wanted, busy: &[], prefs: &limited });
        assert!(!out.is_empty(), "超过节点上限也要给出已找到的最优");
        assert!(out.iter().all(|p| p.conflicts == 0));
    }

    // ---------------------------------------------------------------- 命令层 / 能力门（Task 8）
    fn test_store(name: &str) -> (crate::store::Store, std::path::PathBuf) {
        let dir = tmp_dir(name);
        let store = crate::store::Store::open_at(&dir.join("lumina.db")).unwrap();
        (store, dir)
    }

    #[test]
    fn course_commands_are_denied_without_capability() {
        let (store, dir) = test_store("deny");
        let out = catalog_with(&store, &dir, "529");
        assert_eq!(out["ok"], json!(false));
        assert_eq!(out["denied"], json!(true));
        let out = check_with(&store, &dir, "529", &json!({}), &["A.01".to_string()]);
        assert_eq!(out["denied"], json!(true));
        let out = fetch_with(&store, &dir, "529", |_sem| Ok(Vec::new()));
        assert_eq!(out["denied"], json!(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_reads_seed_when_capable() {
        let (store, dir) = test_store("catalog");
        crate::account::test_login_token(&store);
        store.set_setting("server_capabilities", COURSE_SELECTION_CAP).unwrap();
        let out = catalog_with(&store, &dir, "529");
        assert_eq!(out["ok"], json!(true));
        assert_eq!(out["capability"], json!(true));
        assert_eq!(out["semester"], "529");
        assert_eq!(out["kind"], "seed", "没有缓存时读示例数据，并标出来源");
        assert_eq!(out["fetchedAt"], "");
        assert_eq!(out["lessons"].as_array().unwrap().len(), 180);
        let first = &out["lessons"][0];
        assert!(first["route"]["kind"].is_string());
        // 别的学期没数据 → 明确报错，不拿 529 顶替
        let missing = catalog_with(&store, &dir, "527");
        assert_eq!(missing["ok"], json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_and_conflicts_use_profile_and_cache() {
        let (store, dir) = test_store("check");
        crate::account::test_login_token(&store);
        store.set_setting("server_capabilities", COURSE_SELECTION_CAP).unwrap();
        let profile = json!({"grade": "2026", "dept": "计算与智能创新学院", "major": "人工智能"});
        let out = check_with(
            &store,
            &dir,
            "529",
            &profile,
            &["MATH10027.14".to_string(), "MATH10027.02".to_string(), "GEND10001.01".to_string()],
        );
        assert_eq!(out["ok"], json!(true));
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["code"], "MATH10027.14");
        assert_eq!(items[0]["level"], "ok", "本院 2026 级：{:?}", items[0]);
        assert_eq!(items[1]["level"], "no", "经济学院留学生班：{:?}", items[1]);
        // 军事理论：学生类别没填 → 不能判死
        assert_eq!(items[2]["level"], "maybe", "{:?}", items[2]);
        // 同一时间两门微积分 → 星期三、星期五各撞一次
        let conf = conflicts_with(&store, &dir, "529", &["MATH10027.14".to_string(), "MATH10027.15".to_string()]);
        assert_eq!(conf["ok"], json!(true));
        assert_eq!(conf["items"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_writes_calendar_from_snapshot() {
        let (store, dir) = test_store("import");
        crate::account::test_login_token(&store);
        store.set_setting("server_capabilities", COURSE_SELECTION_CAP).unwrap();
        let out = import_with(&store, &dir, "529", &["GEND10001.15".to_string()], "2026-09-07");
        // GEND10001.15：1~8 周 童效平、9~16 周 张明，都在星期五 1~2 节 → 周次各 1 次、共 16 条
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(out["added"], json!(16), "{out}");
        let events = store.events_between("2026-09-11", "2026-09-11").unwrap_or_default();
        assert_eq!(events.len(), 1, "第 1 周星期五 09-11 有一节");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------------------------------------------------------- 复审修复
    #[test]
    fn grade_priority_is_always_reported() {
        // 院系段过了，另一段只有「年级包含：2025」不匹配 → 不能悄悄吞掉优先级
        let l = lesson_with("适用业务类型：本研融通 院系包含：法学院 适用业务类型：本研融通 年级包含：2025");
        let v = check_lesson(&l, &p("2026", "法学院", "法学"));
        assert_eq!(v.level, "maybe", "年级不优先 → 最多「可能能选」：{:?}", v.reasons);
        assert!(v.reasons.iter().any(|r| r.effect == "priority"), "{:?}", v.reasons);
    }

    #[test]
    fn unknown_level_does_not_make_pg_course_ok_for_ug() {
        let l = lesson_with("适用业务类型：研究生 学历层次包含：硕士");
        let v = check_lesson_for_route(&l, &Profile::default(), RouteKind::Ug);
        assert_eq!(v.level, "maybe", "学历层次没填时研究生课不能被判「能选」：{:?}", v.reasons);
        let known = check_lesson_for_route(&l, &Profile { level: "本科".into(), ..Default::default() }, RouteKind::Ug);
        assert_eq!(known.level, "no");
    }

    #[test]
    fn unrecognised_business_types_are_flagged_and_not_pg() {
        let l = Lesson { sel: "适用业务类型：研究生课程补修 学历层次包含：硕士".into(), ..Default::default() };
        assert!(matches!(route_for(&l).kind, RouteKind::Ug), "只有精确的「研究生」才归研究生线");
        assert!(route_for(&l).reason.contains("未识别"), "{}", route_for(&l).reason);
    }

    #[test]
    fn solver_explains_why_a_required_course_has_no_sections() {
        let mut a = L("A.01", "A", "甲", vec![b(vec![1], 2, 3, 4)]);
        a.sel = "适用业务类型：本研融通 年级不包含：2026".into();
        // A.02 也标成不能选（年级不包含），这样「排不出」的原因就是逐条理由而不是搜索结果为空
        let mut b2 = L("A.02", "A", "甲", vec![b(vec![1], 5, 3, 4)]);
        b2.sel = a.sel.clone();
        let ls = vec![a, b2];
        let prof = Profile { grade: "2026".into(), ..Default::default() };
        let out = solve_plan(&SolveInput { lessons: &ls, profile: &prof, wanted: &[want("A", "")], busy: &[], prefs: &prefs() });
        assert!(out.is_empty());
        let why = why_no_plan(&SolveInput { lessons: &ls, profile: &prof, wanted: &[want("A", "")], busy: &[], prefs: &prefs() });
        assert!(why.iter().any(|r| r.course_code == "A" && r.reason.contains("不能选")), "{:?}", why);
        // 指定老师没有班次
        let ls2 = vec![L("B.01", "B", "甲", vec![b(vec![1], 2, 3, 4)])];
        let why2 = why_no_plan(&SolveInput { lessons: &ls2, profile: &Profile::default(), wanted: &[want("B", "不存在")], busy: &[], prefs: &prefs() });
        assert!(why2.iter().any(|r| r.reason.contains("老师")), "{:?}", why2);
    }

    #[test]
    fn is_today_rejects_unparseable_stamps() {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        assert!(is_today(&format!("{today} 10:00:00")));
        assert!(!is_today(""));
        assert!(!is_today("抓取于"));
        assert!(!is_today("2026-13-40 99:99"));
        assert!(!is_today("2026-11-26 10:00:00"));
    }

    #[test]
    fn failed_fetch_marks_fallback_as_warning() {
        let (store, dir) = test_store("failed-fetch");
        crate::account::test_login_token(&store);
        store.set_setting("server_capabilities", COURSE_SELECTION_CAP).unwrap();
        save_snapshot(&dir, &live_snapshot("529")).unwrap();
        let out = fetch_with(&store, &dir, "529", |_| Err("网络断了".into()));
        assert_eq!(out["ok"], json!(true));
        assert_eq!(out["kind"], json!("cache"));
        assert_eq!(out["attemptFailed"], json!(true), "这次抓取失败了，页面要一直提示");
        assert!(out["warning"].as_str().unwrap().contains("网络断了"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn node_limit_is_clamped() {
        let p = Prefs::from_value(&json!({"node_limit": 9_999_999_999u64}));
        assert!(p.node_limit <= 200_000, "{}", p.node_limit);
    }

    #[test]
    fn every_seed_lesson_parses() {
        let v: Value = serde_json::from_str(SEED_SNAPSHOT).unwrap();
        for one in v["lessons"].as_array().unwrap() {
            assert!(
                one["unparsed"].as_array().unwrap().is_empty(),
                "{} 有看不懂的时间 {:?}",
                one["code"],
                one["unparsed"]
            );
            assert!(
                !one["blocks"].as_array().unwrap().is_empty(),
                "{} 没有时段",
                one["code"]
            );
        }
    }
}
