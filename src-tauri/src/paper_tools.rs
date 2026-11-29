//! 论文工具（本地 + 模型）：查重近似、AI 率启发式、格式美化。
//!
//! 对齐鸿蒙端 `common/PaperTools.ets`。商业化需求 G3/G4/G5：
//!   * 查重 / AI 率是纯本地启发式（不联网、不比对数据库），
//!     接第三方检测服务时把这两个函数换成服务端调用即可，界面不用动；
//!   * 美化走一次模型重排格式，和「概要」共用同一条 `ai::chat` 链路。
use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::store::Store;

/// 文本 → 句子列表（中英文句末标点都算），去掉首尾空白后 ≥6 字才算一句。
fn sentences_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        buf.push(ch);
        if matches!(ch, '。' | '！' | '？' | '.' | '!' | '?' | '\n') {
            let s = buf.trim().to_string();
            if s.chars().count() >= 6 {
                out.push(s);
            }
            buf.clear();
        }
    }
    let tail = buf.trim().to_string();
    if tail.chars().count() >= 6 {
        out.push(tail);
    }
    out
}

/// 去掉所有空白后切成连续 `size` 字的片段（不足 `size` 字返回空）。
fn shingles(text: &str, size: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < size {
        return Vec::new();
    }
    (0..=chars.len() - size)
        .map(|i| chars[i..i + size].iter().collect())
        .collect()
}

fn strip_ws(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 查重报告（本地近似）：句子级完全相同 + 连续 12 字重合，给一个本地近似值。
pub fn duplicate_report(text: &str) -> String {
    let sentences = sentences_of(text);
    if sentences.is_empty() {
        return "没有识别出完整句子，换一段正文再试。".to_string();
    }

    // 1) 完全相同的句子
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut repeated = 0u32;
    for s in &sentences {
        let key = strip_ws(s);
        let n = seen.entry(key).or_insert(0);
        if *n > 0 {
            repeated += 1;
        }
        *n += 1;
    }

    // 2) 连续 12 字重合：把「在两句及以上句子都出现过的 12 字片段」覆盖的字数算出来
    const SIZE: usize = 12;
    let mut gram_sentences: HashMap<String, HashSet<usize>> = HashMap::new();
    for (si, s) in sentences.iter().enumerate() {
        for gram in shingles(s, SIZE) {
            gram_sentences.entry(gram).or_default().insert(si);
        }
    }
    let global: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut covered = vec![false; global.len()];
    if global.len() >= SIZE {
        for i in 0..=global.len() - SIZE {
            let gram: String = global[i..i + SIZE].iter().collect();
            if gram_sentences.get(&gram).map(|set| set.len() >= 2).unwrap_or(false) {
                for k in i..i + SIZE {
                    covered[k] = true;
                }
            }
        }
    }
    let overlap = covered.iter().filter(|b| **b).count();
    let total = global.len();
    let repeated_rate = repeated * 100 / sentences.len() as u32;
    let overlap_rate = if total == 0 { 0 } else { (overlap * 100 / total) as u32 };
    let verdict = if overlap_rate < 5 {
        "基本没有重复，可以放心。"
    } else if overlap_rate < 15 {
        "有少量重复，看看重复的段落能不能改写。"
    } else {
        "重复较多，建议逐段改写并补引用。"
    };

    format!(
        "句子数：{}\n完全重复的句子：{} 句（{}%）\n连续 {} 字重合占比：{}%\n\n综合评价：{}\n\n说明：这是本地近似检测，只比对「这篇文章自己」的句子与片段，不联网、不比对数据库；正式查重请用学校指定的系统。",
        sentences.len(), repeated, repeated_rate, SIZE, overlap_rate, verdict
    )
}

/// AI 率启发式（本地）：句长方差、连接词密度、列表/条目结构，给一个 0–95 的估计。
pub fn ai_rate_report(text: &str) -> String {
    let sentences = sentences_of(text);
    if sentences.len() < 3 {
        return "句子太少（<3），至少粘贴一段完整正文。".to_string();
    }

    let lens: Vec<usize> = sentences.iter().map(|s| strip_ws(s).chars().count()).collect();
    let avg = lens.iter().sum::<usize>() as f64 / sentences.len() as f64;
    let variance = lens
        .iter()
        .map(|l| {
            let d = *l as f64 - avg;
            d * d
        })
        .sum::<f64>()
        / sentences.len() as f64;
    let sd = variance.sqrt();

    // 人写的句子长短差得多；AI 写的更整齐（标准差小）
    let mut score = 0i32;
    if sd < avg * 0.25 {
        score += 35;
    } else if sd < avg * 0.4 {
        score += 20;
    }

    const CONNECTORS: [&str; 9] = [
        "因此", "此外", "然而", "总之", "综上所述", "首先", "其次", "最后", "值得注意",
    ];
    let mut connector_hits = 0usize;
    for c in CONNECTORS {
        let mut idx = 0usize;
        while let Some(pos) = text[idx..].find(c) {
            connector_hits += 1;
            idx += pos + c.len();
        }
    }
    if connector_hits as f64 >= sentences.len() as f64 * 0.3 {
        score += 25;
    } else if connector_hits as f64 >= sentences.len() as f64 * 0.15 {
        score += 12;
    }

    let colon_list = text.matches('：').count();
    if colon_list >= 3 {
        score += 15;
    }
    let em_dash = text.matches("——").count();
    if em_dash >= 2 {
        score += 10;
    }

    // 列表/条目：\d+[\.、] 或 · 或 "- "
    let mut bullet_like = 0usize;
    let mut prev_digit = false;
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            prev_digit = true;
        } else if (ch == '.' || ch == '、') && prev_digit {
            bullet_like += 1;
            prev_digit = false;
        } else {
            prev_digit = false;
        }
    }
    bullet_like += text.matches('·').count();
    bullet_like += text.matches("- ").count();
    if bullet_like >= 4 {
        score += 15;
    }

    if score > 95 {
        score = 95;
    }

    let verdict = if score < 30 {
        "读起来偏「人写」：句子长短不一，口语与书面混着来。"
    } else if score < 60 {
        "介于两者之间：结构有些整齐，可以打散几处排比。"
    } else {
        "读起来偏「机器味」：建议把长句拆开、加些具体细节和个人语气。"
    };

    format!(
        "估算 AI 率：{}%\n平均句长 {} 字，句长标准差 {}\n连接词命中 {} 次，列表/条目 {} 处\n\n{}\n\n说明：这是根据句长分布、连接词密度、列表结构算的本地启发式，跟知网 / Turnitin 的 AI 检测不是一回事，只作写作自查参考。",
        score,
        avg.round() as i64,
        sd.round() as i64,
        connector_hits,
        bullet_like,
        verdict
    )
}

/// 美化：调用一次模型重排格式（标题层级、参考文献、统一标点），不改内容。
pub fn beautify(store: &Store, title: &str, text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.chars().count() < 40 {
        return json!({
            "ok": false, "text": "", "need_key": false,
            "error": "原文太短（至少 40 字）：把这篇的摘要或正文贴过来再试",
        });
    }

    // 没配置 / 没 Key：说清楚，别让按钮点了没反应
    let state = crate::ai::config_state(store);
    if state.get("has_key").and_then(|one| one.as_bool()) != Some(true) {
        let hint = state.get("error").and_then(|one| one.as_str()).unwrap_or("").to_string();
        let message = if hint.is_empty() {
            "还没有可用的模型：去 设置 → AI（API 服务）里填好接口地址和 API Key".to_string()
        } else {
            hint
        };
        return json!({ "ok": false, "text": "", "need_key": true, "error": message });
    }

    let sys = "你是论文排版助手。只做结构和格式上的整理：给出层级清楚的标题（一到三级）、\
        统一标点（中文用全角）、段落之间空一行、参考文献按 GB/T 7714 顺序编号；\
        不要改写内容、不要增删事实、不要加新的参考文献。直接输出整理后的全文。";
    let clipped: String = trimmed.chars().take(6000).collect();
    let body = if title.trim().is_empty() {
        clipped
    } else {
        format!("标题：{}\n\n{}", title.trim(), clipped)
    };
    let messages = vec![
        json!({ "role": "system", "content": sys }),
        json!({ "role": "user", "content": body }),
    ];

    match crate::ai::chat(store, &messages, Some(0.3)) {
        Ok(out) if !out.trim().is_empty() => {
            json!({ "ok": true, "text": out.trim(), "error": "" })
        }
        Ok(_) => json!({ "ok": false, "text": "", "error": "模型这次没返回内容，再试一次" }),
        Err(exc) => json!({ "ok": false, "text": "", "error": format!("调用模型失败：{exc}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_short_text_are_reported() {
        assert!(duplicate_report("").contains("没有识别出完整句子"));
        assert!(ai_rate_report("很短").contains("句子太少"));
    }

    #[test]
    fn repeated_sentences_are_counted() {
        let text = "这是一个用于查重测试的句子，长度足够。\
                    这是一个用于查重测试的句子，长度足够。\
                    这是一个用于查重测试的句子，长度足够。";
        let report = duplicate_report(text);
        assert!(report.contains("句子数：3"), "报告里应有句子数：{report}");
        assert!(report.contains("完全重复的句子：2"), "报告里应有重复句数：{report}");
        assert!(report.contains("66%"), "重复率 2/3 应约 66%：{report}");
    }

    #[test]
    fn distinct_text_has_low_overlap() {
        let text = "第一句话在讲机器学习模型的训练方法。\
                    第二句话讲的是自然语言处理的应用场景。\
                    第三句话讨论统计推断的基本原理。\
                    第四句话介绍图论在推荐系统里的作用。";
        let report = duplicate_report(text);
        assert!(
            report.contains("基本没有重复") || report.contains("有少量重复"),
            "四句不同的中文不该判成重复较多：{report}"
        );
    }

    #[test]
    fn ai_rate_reports_number_and_verdict() {
        let text = "首先，本文介绍背景。其次，本文给出方法。最后，本文总结结论。\
                    因此，这个方法有效。此外，还可以推广。综上所述，本文有贡献。";
        let report = ai_rate_report(text);
        assert!(report.contains("估算 AI 率："), "应有 AI 率数字：{report}");
        assert!(report.contains("平均句长"), "应报告平均句长：{report}");
    }
}
