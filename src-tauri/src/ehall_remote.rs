//! eHall 卡片"会话直连"刷新（对应旧版 `ehall_bridge.py`）。
//!
//! 与粘贴抓取的关系：解析逻辑完全复用 `ehall_grab::store_cache`（同一套正则/字段），
//! 这里只负责"带着 UIS 会话把页面取回来"。取不到就报错并保留原有缓存，不清空。
use serde_json::{json, Value};

use crate::store::Store;
use crate::uis;

const CARDS: [(&str, &str, &str); 6] = [
    ("card", "校园卡余额", "ehall_json_card"),
    ("bus", "校车安排", "ehall_json_bus"),
    ("sports", "体育刷锻", "ehall_json_sports"),
    ("library_people", "图书馆人数", "ehall_json_library_people"),
    ("ehall_todo", "我的 ehall 通知", "ehall_json_ehall_todo"),
    ("empty_room", "空教室", "ehall_json_empty_room"),
];

fn agent(url: &str) -> ureq::Agent {
    crate::net::with_proxy(
        ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(25))
            .redirects(5)
            .user_agent(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/120.0 Safari/537.36",
            )
,
        crate::get_store(),
        url,
    )
    .build()
}

fn card_url(store: &Store, source_key: &str) -> String {
    store
        .setting(source_key)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            store
                .setting("ehall_url")
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or_default()
}

/// 用会话取一页（返回最终 URL 与正文）
fn fetch_page(jar: &uis::Jar, url: &str) -> Result<(String, String), String> {
    let response = agent(url)
        .get(url)
        .set("Cookie", &jar.to_header_for_url(url))
        .call()
        .map_err(|exc| format!("打开 {url} 失败：{exc}"))?;
    let final_url = response.get_url().to_string();
    let text = response
        .into_string()
        .map_err(|exc| format!("读页面失败：{exc}"))?;
    Ok((final_url, text))
}

/// 刷新全部已配置地址的卡片；返回每张卡的结果
pub fn refresh_all(store: &Store) -> Value {
    let mut results: Vec<Value> = Vec::new();
    let mut need_login = false;
    for (key, title, source_key) in CARDS {
        // 空教室是「交互卡」：得先在空教室页里选好校区/教学楼再看结果，批量同步替不了它，
        // 而且通用解析会把结构化缓存（`rooms`）覆盖成一段碎文字。
        // 旧版 `ehall_bridge.INTERACTIVE_CARDS` 同样是跳过，不是抓。
        // 刷锻来自独立体育查询系统。用户在官方入口登录后由窗口读取个人考勤结果，
        // eHall 通用会话不适用，也不能拿公告首页去刷新个人次数。
        if key == "empty_room" || key == "sports" {
            continue;
        }
        let url = card_url(store, source_key);
        if url.is_empty() {
            results.push(json!({ "key": key, "title": title, "ok": false, "error": "没填地址" }));
            continue;
        }
        let jar = match uis::visit_with_session(store, &url) {
            Ok((final_url, jar)) => {
                if final_url.contains("id.fudan.edu.cn") {
                    need_login = true;
                    results.push(json!({
                        "key": key, "title": title, "ok": false,
                        "error": "会话无效（被踢到统一身份认证）",
                    }));
                    continue;
                }
                jar
            }
            Err(exc) => {
                results.push(json!({ "key": key, "title": title, "ok": false, "error": exc }));
                continue;
            }
        };
        match fetch_page(&jar, &url) {
            Ok((final_url, text)) => {
                if final_url.contains("id.fudan.edu.cn") {
                    need_login = true;
                    results.push(json!({
                        "key": key, "title": title, "ok": false,
                        "error": "会话无效（页面跳到登录页）",
                    }));
                    continue;
                }
                // 校车卡按方向筛选（旧版 dashboard_bus_directions）
                let text = if key == "bus" {
                    filter_by_directions(&text, &bus_directions(store))
                } else {
                    text
                };
                // 复用粘贴抓取那套解析 + 写缓存
                let stored = crate::ehall_grab::store_cache(store, key, &url, &text);
                let ok = stored.get("ok").and_then(|one| one.as_bool()).unwrap_or(false);
                results.push(json!({
                    "key": key, "title": title, "ok": ok,
                    "value": stored.get("value").cloned().unwrap_or(json!("")),
                    "cache": stored,
                }));
            }
            Err(exc) => {
                results.push(json!({ "key": key, "title": title, "ok": false, "error": exc }));
            }
        }
    }
    let ok_count = results
        .iter()
        .filter(|one| one["ok"] == true)
        .count();
    json!({
        "ok": ok_count > 0,
        "refreshed": ok_count,
        "total": results.len(),
        "need_login": need_login,
        "cards": results,
    })
}


/// 旧版 `dashboard_bus_directions`：校车卡只看指定方向（逗号分隔，任一命中即保留该行）
pub fn bus_directions(store: &Store) -> Vec<String> {
    store
        .setting("dashboard_bus_directions")
        .unwrap_or_default()
        .split([',', '，', ';', '、', '\n'])
        .map(|one| one.trim().to_string())
        .filter(|one| !one.is_empty())
        .collect()
}

/// 按方向关键字过滤页面文本：保留含任一关键字的行（没有关键字就原样返回）
fn filter_by_directions(text: &str, directions: &[String]) -> String {
    if directions.is_empty() {
        return text.to_string();
    }
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| directions.iter().any(|one| line.contains(one)))
        .collect();
    if kept.is_empty() {
        // 一行都没命中：宁可给原文，也不要给出空结果让用户以为没数据
        return text.to_string();
    }
    kept.join("\n")
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_table_matches_dashboard_keys() {
        let keys: Vec<&str> = CARDS.iter().map(|(key, _, _)| *key).collect();
        assert_eq!(
            keys,
            vec!["card", "bus", "sports", "library_people", "ehall_todo", "empty_room"]
        );
        // 每张卡的地址键名要和旧版/现有 dashboard 一致
        assert!(CARDS.iter().all(|(_, _, source)| source.starts_with("ehall_json_")));
    }

    /// 真联网：用本机真实会话逐个探候选页面，打印最终地址、长度、关键词命中情况。
    ///
    /// `cargo test ehall_remote::tests::real_probe_card_sources -- --ignored --nocapture --test-threads=1`
    ///
    /// 用途：确认「校园卡 / 校车 / 刷锻 / 图书馆 / ehall 通知」各自该填哪个地址，
    /// 免得把猜的地址写死进默认值。
    #[test]
    #[ignore]
    fn real_probe_card_sources() {
        let store = crate::testdata::real_store("ehall-probe");
        let candidates = [
            "https://ehall.fudan.edu.cn/",
            "https://ecard.fudan.edu.cn/",
            "https://ecard.fudan.edu.cn/epay/",
            "https://lib.fudan.edu.cn/",
            "https://hq.fudan.edu.cn/",
            "https://www.fudan.edu.cn/",
            "https://tyb.fudan.edu.cn/",
        ];
        let keywords = ["校园卡", "余额", "校车", "班车", "刷锻", "图书馆", "在馆", "通知", "待办"];
        for url in candidates {
            match uis::visit_with_session(&store, url) {
                Ok((landed, jar)) => {
                    let (final_url, text) = match fetch_page(&jar, url) {
                        Ok(one) => one,
                        Err(exc) => {
                            println!("== {url}\n   取页失败：{exc}");
                            continue;
                        }
                    };
                    let hits: Vec<&str> = keywords
                        .iter()
                        .copied()
                        .filter(|word| text.contains(word))
                        .collect();
                    let head: String = text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(100)
                        .collect();
                    println!(
                        "== {url}\n   落地={}\n   长度={} 关键词={:?}\n   开头={head}",
                        crate::shorten_url(&final_url),
                        text.chars().count(),
                        hits,
                    );
                    if url.contains("ehall.fudan.edu.cn") {
                        // eHall 首页里找 appShow?appId=… 的条目，后面按服务名筛
                        let mut seen: Vec<String> = Vec::new();
                        for piece in text.split("appShow?appId=").skip(1) {
                            let id: String = piece.chars().take_while(|one| one.is_ascii_digit()).collect();
                            if !id.is_empty() && !seen.contains(&id) {
                                seen.push(id);
                            }
                        }
                        println!("   appShow ids（前 30）：{:?}", &seen[..seen.len().min(30)]);
                    }
                    let _ = landed;
                }
                Err(exc) => println!("== {url}\n   会话访问失败：{exc}"),
            }
        }
    }
}
