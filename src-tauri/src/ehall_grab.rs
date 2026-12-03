//! ehall 卡片实时抓取：在 WebView2 里打开目标页面 → DOM 文本回传 Rust → 解析 → 写缓存。
//!
//! 为什么这么做：
//! * 登录态就在这个 WebView 的 profile 里，不用去搬 Chromium 的 cookie 库；
//! * 回传缓存的形状与旧版 `ehall_cache_<key>` 一致，仪表板和空教室页不用改。
use serde_json::{json, Value};

use crate::store::Store;

pub const SPORTS_SOURCE: &str = "https://fdtyjw.fudan.edu.cn/sportscore/";
pub const ID_ENTRY: &str = "https://id.fudan.edu.cn/";
pub const SPORTS_QUERY: &str = include_str!("sports_query.js");
const SPORTS_RETIRED: &str = "体育系统的学生登录入口已跳到旧版统一身份认证停服公告，本次未取得个人刷锻次数。";
const SPORTS_NEEDS_SERVICE: &str = "体育系统仍显示学生登录页。请在新版统一身份认证应用大厅选择体育服务，再回查个人课外活动考勤。";

pub fn sports_notice(url: &tauri::Url) -> bool {
    url.scheme() == "https" && url.host_str() == Some("tac.fudan.edu.cn")
        && url.port_or_known_default() == Some(443) && url.path() == "/thirds/tjb.act"
}

pub fn sports_page(url: &str) -> bool {
    tauri::Url::parse(url).is_ok_and(|page| {
        page.scheme() == "https" && page.host_str() == Some("fdtyjw.fudan.edu.cn")
            && page.port_or_known_default() == Some(443)
            && (page.path() == "/sportscore" || page.path().starts_with("/sportscore/"))
    })
}

pub fn trusted_sports_cache(cache: &Value) -> bool {
    cache["source"].as_str() == Some(SPORTS_SOURCE)
        && cache["url"].as_str().is_some_and(sports_page)
}

#[cfg(desktop)]
pub fn monitor_sports_result(window: tauri::WebviewWindow) {
    use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc};
    use std::time::Duration;
    use tauri::{Emitter, Manager, WindowEvent};

    // 顶层加载完成不代表同域框架里的个人考勤已加载完成。
    let closed = Arc::new(AtomicBool::new(false));
    let on_close = Arc::clone(&closed);
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) { on_close.store(true, Ordering::Relaxed); }
    });
    let app = window.app_handle().clone();
    std::thread::spawn(move || {
        while !closed.load(Ordering::Relaxed) {
            let Ok(url) = window.url() else { break };
            let hub = url.origin().ascii_serialization() == "https://id.fudan.edu.cn" && url.path() == "/uc/";
            if sports_page(url.as_str()) || sports_notice(&url) || hub {
                let (tx, rx) = mpsc::sync_channel(1);
                if window.eval_with_callback(SPORTS_QUERY, move |json| { let _ = tx.try_send(json); }).is_err() { break; }
                let outcome = rx.recv_timeout(Duration::from_secs(3)).ok()
                    .and_then(|text| serde_json::from_str::<Value>(&text).ok());
                if let Some(result) = outcome {
                    if record_sports_outcome(crate::get_store(), &result).is_ok_and(|updated| updated) {
                        let _ = app.emit_to("main", "sports-updated", ());
                        let _ = window.close();
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
    });
}

pub fn record_sports_outcome(store: &Store, result: &Value) -> Result<bool, String> {
    match result["state"].as_str() {
        Some("needs_service") => {
            if !result["url"].as_str().is_some_and(sports_page) {
                return Err("体育登录页来源无效".into());
            }
            store.set_setting("ehall_sports_status", SPORTS_NEEDS_SERVICE).map_err(|e| e.to_string())?;
        }
        Some("retired") => {
            if !result["url"].as_str().and_then(|u| tauri::Url::parse(u).ok()).as_ref().is_some_and(sports_notice) {
                return Err("体育登录公告来源无效".into());
            }
            if store.setting("ehall_sports_status").as_deref() != Some(SPORTS_RETIRED) {
                store.set_setting("ehall_sports_status", SPORTS_RETIRED).map_err(|e| e.to_string())?;
            }
        }
        Some("result") => {
            let url = result["url"].as_str().filter(|u| sports_page(u)).ok_or("体育结果来源无效")?;
            let count = result["count"].as_u64().and_then(|v| u32::try_from(v).ok()).ok_or("体育结果缺少有效次数")?;
            let saved = save_sports_count(store, url, format!("{count}次"));
            if saved["ok"] != true { return Err(saved["error"].as_str().unwrap_or("无法保存刷锻次数").into()); }
            store.set_setting("ehall_sports_status", "").map_err(|e| e.to_string())?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn sports_count(url: &str, text: &str) -> Option<String> {
    if !sports_page(url) || text.contains("通知公告") || text.contains("出勤次数查询方式") {
        return None;
    }
    let labels = ["课外活动考勤次数", "课外锻炼次数", "实际刷锻次数", "刷锻次数",
                  "实际出勤次数", "有效锻炼次数", "有效出勤次数", "出勤次数"];
    let exercise_result = text.lines().map(str::trim).any(|line| {
        matches!(line, "课外活动考勤" | "我的课外活动考勤" | "课外锻炼考勤" | "个人刷锻记录")
    });
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty()).peekable();
    while let Some(line) = lines.next() {
        let Some(label) = labels.iter().find(|label| line.starts_with(**label)) else { continue };
        if label.contains("出勤") && !exercise_result {
            continue;
        }
        let rest = line[label.len()..].trim_start_matches(['：', ':', ' ', '\t']).trim();
        let number = if rest.is_empty() { lines.peek().copied().unwrap_or("") } else { rest };
        let digits = number.strip_suffix('次').unwrap_or(number).trim();
        if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
            if let Ok(value) = digits.parse::<u32>() {
                return Some(format!("{value}次"));
            }
        }
    }
    None
}

/// DOM 文本 → 卡片内容。返回 (ok, value, lines, error)
pub fn parse(key: &str, url: &str, text: &str) -> (bool, String, Vec<String>, String) {
    if key == "sports" {
        return match sports_count(url, text) {
            Some(count) => (true, count, vec![], String::new()),
            None => (false, String::new(), vec![], "请在体育管理综合查询系统登录，再打开个人课外活动考勤结果".into()),
        };
    }
    let lower_url = url.to_lowercase();
    if lower_url.contains("id.fudan.edu.cn") || lower_url.contains("/login") {
        return (false, String::new(), Vec::new(),
                "页面被跳到登录页：请在 eHall 窗口里登录一次再同步".to_string());
    }
    let lines: Vec<String> = text
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return (false, String::new(), Vec::new(), "页面是空的（可能还没加载完）".to_string());
    }
    if lower_url.contains("ehall.fudan.edu.cn") && text.contains("统一身份认证") {
        return (false, String::new(), Vec::new(),
                "还没登录 eHall：在窗口里登录后再同步".to_string());
    }

    let preview: Vec<String> = lines.iter().take(6).cloned().collect();
    let compact = lines.join(" ");

    let value = match key {
        "card" => find_money(&compact),
        "library_people" => find_count(&compact, &["人"]).unwrap_or_default(),
        _ => String::new(),
    };
    // 页面必须「像」这张卡。抓取窗口没填地址时会先落在 eHall 首页，
    // 那里也有文字甚至数字；不加这道闸，首页会被当成余额/在馆人数写进缓存，
    // 还会把首页地址记成来源地址（2026-11-23 的卡片就是这么跑偏的）。
    let label = match key {
        "card" => "校园卡余额",
        "bus" => "校车安排",
        "library_people" => "图书馆人数",
        "ehall_todo" => "eHall 通知",
        "empty_room" => "空教室",
        _ => key,
    };
    let expects: &[&str] = match key {
        "card" => &["余额", "校园卡", "一卡通"],
        "bus" => &["校车", "班车", "时刻", "发车"],
        "library_people" => &["在馆", "图书馆", "座位"],
        "ehall_todo" => &["通知", "待办", "消息"],
        "empty_room" => &["教室", "空闲"],
        _ => &[],
    };
    let matched = expects.is_empty() || expects.iter().any(|word| compact.contains(word));
    if !value.is_empty() && matched {
        return (true, value, preview, String::new());
    }
    if !matched {
        return (
            false,
            String::new(),
            preview,
            format!("当前页面不像「{label}」的数据页（没找到关键词）；在窗口里点进对应服务再试"),
        );
    }
    // 通用兜底：取第一句像「结论」的文字（校车 / 通知这类没有固定数值的卡）
    let fallback = preview
        .iter()
        .find(|line| line.chars().count() <= 24 && !line.contains("登录"))
        .cloned()
        .unwrap_or_else(|| "已抓到页面".to_string());
    (true, fallback, preview, String::new())
}

/// 余额：`¥128.50` / `¥ 128.50` / `128.50 元`
fn find_money(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    // ① ¥ 后面跟数字
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '¥' || *ch == '￥' {
            let mut digits = String::new();
            for next in chars.iter().skip(index + 1) {
                if next.is_ascii_digit() || *next == '.' {
                    digits.push(*next);
                } else if next.is_whitespace() && digits.is_empty() {
                    continue;
                } else {
                    break;
                }
            }
            if !digits.is_empty() && digits.trim_matches('.').parse::<f64>().is_ok() {
                return format!("¥{}", digits.trim_matches('.'));
            }
        }
    }
    // ② 数字后面跟「元」
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '元' {
            let mut digits: Vec<char> = Vec::new();
            for before in chars[..index].iter().rev() {
                if before.is_ascii_digit() || *before == '.' {
                    digits.push(*before);
                } else if before.is_whitespace() && digits.is_empty() {
                    continue;
                } else {
                    break;
                }
            }
            digits.reverse();
            let value: String = digits.into_iter().collect();
            if !value.is_empty() && value.trim_matches('.').parse::<f64>().is_ok() {
                return format!("¥{}", value.trim_matches('.'));
            }
        }
    }
    String::new()
}

/// 数字 + 单位（允许数字和单位之间有空格）
fn find_count(text: &str, units: &[&str]) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    for unit in units {
        let mut start = 0usize;
        while start < chars.len() {
            let Some(found) = text[start..].find(unit) else {
                break;
            };
            let at = start + found;
            let char_index = text[..at].chars().count();
            let mut digits: Vec<char> = Vec::new();
            for before in chars[..char_index].iter().rev() {
                if before.is_ascii_digit() {
                    digits.push(*before);
                } else if before.is_whitespace() && digits.is_empty() {
                    continue;
                } else {
                    break;
                }
            }
            digits.reverse();
            let value: String = digits.into_iter().collect();
            if !value.is_empty() {
                return Some(format!("{value}{unit}"));
            }
            start = at + unit.len();
        }
    }
    None
}

/// 写缓存（形状与旧版一致）
///
/// 两条规矩（2026-11-23）：
/// * **解析失败不覆盖已经成功过的缓存**：抓取窗口可能还停在首页 / 登录页，那时的正文
///   解析不出余额，直接写会把上一次的好数据冲掉；
/// * **解析成功就记住来源地址**：抓取窗口里用户自己点进服务页后，把最终地址写回
///   `ehall_json_<key>`，以后「同步 ehall」就能直接会话直连刷新，不用再打开窗口。
pub fn store_cache(store: &Store, key: &str, url: &str, text: &str) -> Value {
    let (ok, value, lines, error) = parse(key, url, text);
    // 体育系统首页是公共公告。只保存通过判定的个人次数，不落盘整页或登录跳转参数。
    if key == "sports" {
        if !ok {
            return json!({ "ok": false, "error": error });
        }
        return save_sports_count(store, url, value);
    }
    let existing_ok = store
        .setting(&format!("ehall_cache_{key}"))
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|cache| cache.get("ok").and_then(|one| one.as_bool()))
        .unwrap_or(false);
    if !ok && existing_ok {
        return json!({
            "ok": false,
            "value": "",
            "lines": [],
            "rows": [],
            "error": error,
            "url": url,
            "kept": true,
        });
    }
    if ok && !url.trim().is_empty() {
        let source_key = format!("ehall_json_{key}");
        let current = store.setting(&source_key).unwrap_or_default();
        if current.trim().is_empty() {
            let _ = store.set_setting(&source_key, url.trim());
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_secs_f64())
        .unwrap_or(0.0);
    let payload = json!({
        "ok": ok,
        "value": value,
        "lines": lines,
        "rows": [],
        "text": text.chars().take(2000).collect::<String>(),
        "error": error,
        "url": url,
        "ts": now,
    });
    let _ = store.set_setting(&format!("ehall_cache_{key}"), &payload.to_string());
    let _ = store.set_setting(&format!("ehall_cache_at_{key}"), &now.to_string());
    payload
}

fn save_sports_count(store: &Store, url: &str, value: String) -> Value {
    let mut page = tauri::Url::parse(url).expect("sports_page validated the URL");
    page.set_query(None);
    page.set_fragment(None);
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|v| v.as_secs()).unwrap_or_default();
    let payload = json!({ "ok": true, "value": value, "lines": [], "rows": [],
        "source": SPORTS_SOURCE, "url": page.as_str(), "ts": ts });
    match store.set_setting("ehall_cache_sports", &payload.to_string()) {
        Ok(_) => {
            let _ = store.set_setting("ehall_cache_at_sports", &ts.to_string());
            payload
        }
        Err(err) => json!({ "ok": false, "error": err.to_string() }),
    }
}

/// 注入到目标页面的脚本：等页面稳下来，把正文回传
pub fn grab_script(key: &str) -> String {
    format!(
        r#"(function(){{
  var key = {key:?};
  function mark(state) {{
    try {{ document.title = "grab-" + state; }} catch (e) {{}}
    try {{ location.hash = "grab-" + state; }} catch (e) {{}}
  }}
  function invoke(cmd, payload) {{
    var internals = window.__TAURI_INTERNALS__;
    if (internals && typeof internals.invoke === "function") {{
      return internals.invoke(cmd, payload);
    }}
    var api = window.__TAURI__;
    if (api && api.core && typeof api.core.invoke === "function") {{
      return api.core.invoke(cmd, payload);
    }}
    return null;
  }}
  function send() {{
    var text = (document.body ? document.body.innerText : "") || "";
    if (!text.trim()) {{ mark("empty"); return; }}
    var pending = invoke("ehall_ingest", {{
      key: key, url: String(location.href), text: text.slice(0, 200000)
    }});
    if (!pending) {{ mark("noipc"); return; }}
    pending.then(function () {{ mark("ok"); }})
           .catch(function (err) {{ mark("denied"); }});
  }}
  setTimeout(send, 3000);
  setTimeout(send, 8000);
  setTimeout(send, 14000);
  // SPA 里点进某个服务不会重新加载页面：盯着地址变化，变了就再回传一次。
  // 这样「打开 eHall 首页 → 登录 → 点进校园卡/图书馆…」也能抓到，而不是只在 3/8/14 秒各抓一次。
  var lastHref = String(location.href);
  function sendIfChanged() {{
    var href = String(location.href);
    if (href === lastHref) {{ return; }}
    lastHref = href;
    setTimeout(send, 1500);
  }}
  try {{
    var push = history.pushState;
    history.pushState = function () {{
      var out = push.apply(this, arguments);
      sendIfChanged();
      return out;
    }};
  }} catch (e) {{}}
  try {{
    var replace = history.replaceState;
    history.replaceState = function () {{
      var out = replace.apply(this, arguments);
      sendIfChanged();
      return out;
    }};
  }} catch (e) {{}}
  window.addEventListener("popstate", sendIfChanged);
  window.addEventListener("hashchange", sendIfChanged);
  setInterval(sendIfChanged, 2000);
}})();"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_redirect_is_reported() {
        let (ok, _, _, error) = parse("card", "https://id.fudan.edu.cn/ac/#/index", "登录 请选择");
        assert!(!ok);
        assert!(error.contains("登录"));
    }

    #[test]
    fn sports_requires_an_official_personal_count() {
        let url = "https://fdtyjw.fudan.edu.cn/sportscore/";
        assert_eq!(parse("sports", url, "课外活动考勤次数：0 次").1, "0次");
        assert_eq!(parse("sports", url, "实际刷锻次数\t12").1, "12次");
        assert_eq!(parse("sports", url, "课外活动考勤\n出勤次数：9次").1, "9次");
        for text in ["通知公告\n出勤次数查询方式：1、查询地址", "通知公告\n出勤次数：30次", "体育课考勤\n出勤次数：2次", "跑步里程：12 公里",
                     "刷锻标准为 30 次", "课外活动考勤次数：3.5 公里"] {
            assert!(!parse("sports", url, text).0, "{text}");
        }
        assert!(!parse("sports", "https://ehall.fudan.edu.cn/", "实际刷锻次数：12 次").0);
        assert!(!parse("sports", "https://fdtyjw.fudan.edu.cn/sportscore-extra/", "实际刷锻次数：12 次").0);
    }

    #[test]
    fn sports_cache_keeps_only_verified_results_and_no_query_parameters() {
        let store = Store::open_at(std::path::Path::new(":memory:")).unwrap();
        let old = json!({"ok":true,"value":"22公里","url":"https://ehall.fudan.edu.cn/"});
        assert!(!trusted_sports_cache(&old));
        let page = format!("{SPORTS_SOURCE}attendance.aspx?session=example");
        let good = store_cache(&store, "sports", &page, "课外活动考勤次数：12次");
        assert!(trusted_sports_cache(&good));
        assert_eq!(good["value"], "12次");
        assert!(!good.to_string().contains("session"));
        let bad = store_cache(&store, "sports", SPORTS_SOURCE, "通知公告");
        assert_eq!(bad["ok"], false);
        let stored: Value = serde_json::from_str(&store.setting("ehall_cache_sports").unwrap()).unwrap();
        assert_eq!(stored, good);
    }

    #[test]
    fn sports_query_outcomes_distinguish_zero_retirement_and_cancellation() {
        let store = Store::open_at(std::path::Path::new(":memory:")).unwrap();
        for outcome in [json!({"state":"waiting"}), json!({"state":"cancelled"})] {
            assert!(!record_sports_outcome(&store, &outcome).unwrap());
            assert!(store.setting("ehall_cache_sports").is_none());
        }
        for outcome in [
            json!({"state":"result","url":SPORTS_SOURCE}),
            json!({"state":"result","url":"https://example.org/","count":15}),
            json!({"state":"result","url":SPORTS_SOURCE,"count":-1}),
            json!({"state":"retired","url":SPORTS_SOURCE}),
        ] {
            assert!(record_sports_outcome(&store, &outcome).is_err());
        }
        let result = json!({"state":"result","url":SPORTS_SOURCE,"count":15});
        assert!(record_sports_outcome(&store, &result).unwrap());
        let saved = store.setting("ehall_cache_sports").unwrap();
        let retired = json!({"state":"retired","url":"https://tac.fudan.edu.cn/thirds/tjb.act"});
        assert!(record_sports_outcome(&store, &retired).unwrap());
        assert_eq!(store.setting("ehall_cache_sports").unwrap(), saved);
        assert_eq!(store.setting("ehall_sports_status").as_deref(), Some(SPORTS_RETIRED));
        assert!(record_sports_outcome(&store, &json!({"state":"result","url":SPORTS_SOURCE,"count":0})).unwrap());
        assert_eq!(store.setting("ehall_sports_status").as_deref(), Some(""));
        let cache: Value = serde_json::from_str(&store.setting("ehall_cache_sports").unwrap()).unwrap();
        assert_eq!(cache["value"], "0次");
    }

    #[test]
    fn money_and_counts() {
        let (ok, value, _, _) = parse("card", "https://ecard.fudan.edu.cn/epay/",
                                      "校园卡余额 ¥ 128.50 充值");
        assert!(ok);
        assert_eq!(value, "¥128.50");

        let (_, people, _, _) = parse("library_people", "https://lib.fudan.edu.cn/",
                                      "当前在馆 1234 人 自习座位 320");
        assert_eq!(people, "1234人");
    }

    #[test]
    fn script_mentions_command() {
        let script = grab_script("card");
        assert!(script.contains("ehall_ingest"));
        assert!(script.contains("\"card\""));
    }

    /// 端到端：正文 → 写缓存（形状要和仪表板读的一致）
    #[test]
    fn ingest_writes_cache() {
        let dir = std::env::temp_dir().join(format!("lumina_grab_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("LUMINA_DATA_DIR", &dir);
        let store = crate::store::Store::open().expect("临时库打不开");
        let payload = store_cache(&store, "library_people",
                                  "https://lib.fudan.edu.cn/stat",
                                  "图书馆实时在馆 1234 人\n座位剩余 320");
        assert_eq!(payload["ok"], serde_json::json!(true));
        assert_eq!(payload["value"], serde_json::json!("1234人"));
        let cached = store.setting("ehall_cache_library_people").unwrap_or_default();
        assert!(cached.contains("1234人"), "缓存没写进去：{cached}");
        assert!(store.setting("ehall_cache_at_library_people").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 抓取窗口还停在首页/登录页时，解析失败不能把上一次的好数据冲掉
    #[test]
    fn failed_parse_keeps_previous_good_cache() {
        let dir = std::env::temp_dir().join(format!("lumina_grab_keep_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("LUMINA_DATA_DIR", &dir);
        let store = crate::store::Store::open().expect("临时库打不开");
        let good = store_cache(
            &store,
            "library_people",
            "https://lib.fudan.edu.cn/stat",
            "图书馆实时在馆 1234 人",
        );
        assert_eq!(good["ok"], serde_json::json!(true));

        let bad = store_cache(
            &store,
            "library_people",
            "https://ehall.fudan.edu.cn/",
            "欢迎使用 eHall 服务大厅",
        );
        assert_eq!(bad["ok"], serde_json::json!(false));
        assert_eq!(bad["kept"], serde_json::json!(true));
        let cached = store.setting("ehall_cache_library_people").unwrap_or_default();
        assert!(cached.contains("1234人"), "好缓存被失败结果覆盖了：{cached}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 抓取成功后自动记住来源地址；已经填过的地址不被后来的抓取覆盖
    #[test]
    fn successful_grab_learns_source_url() {
        let dir = std::env::temp_dir().join(format!("lumina_grab_learn_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("LUMINA_DATA_DIR", &dir);
        let store = crate::store::Store::open().expect("临时库打不开");
        assert!(store.setting("ehall_json_card").unwrap_or_default().is_empty());

        let payload = store_cache(
            &store,
            "card",
            "https://ecard.fudan.edu.cn/balance",
            "校园卡余额 ¥ 66.00",
        );
        assert_eq!(payload["ok"], serde_json::json!(true));
        assert_eq!(
            store.setting("ehall_json_card").unwrap_or_default(),
            "https://ecard.fudan.edu.cn/balance"
        );

        store_cache(&store, "card", "https://other.example/card", "校园卡余额 ¥ 1.00");
        assert_eq!(
            store.setting("ehall_json_card").unwrap_or_default(),
            "https://ecard.fudan.edu.cn/balance",
            "已经填好的来源地址不该被覆盖"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
