//! 大课表推送的分片封包（协议 v4.1，对齐手机端 `WearableScheduleSync.sendChunkAt`）
//!
//! 手环端 `sync.js` 的 `acceptChunk` 只认这种信封：
//!
//! ```jsonc
//! { "protocol":"nexio.schedule", "action":"chunk",
//!   "chunk": { "id":"c1a2b3", "i":0, "n":7, "total":21345 },
//!   "text":"<该片原文，不是 JSON>" }
//! ```
//!
//! 每一条约束都对应接收端的一处校验（改之前先看 MI Band Pro 的 `src/common/sync.js`）：
//!
//! - 整包 UTF-8 字节数 **超过 16 KB** 才改走分片（手机端同一阈值）；不超过时仍发整包一条，
//!   这样老 rpk 收小课表的行为完全不变。
//! - 每片原文 ≤ 3 KB，且只能切在字符边界上：各片按 `i` 拼回去必须逐字节等于原 JSON。
//! - `total` 是整包原文按 JS `text.length` 计的长度，即 **UTF-16 码元数**——不是字节数，
//!   也不是 Unicode 标量数（emoji 这类增补平面字符算 2）。手环收齐后拿拼出的
//!   `text.length` 与它比较，差一个数就判「分片不完整」，整包都落不了库。
//! - `i` 从 0 起，`n` 是总片数；`id` 一次推送一个（同包各片共享，新一次推送必须换新的）。
//! - 各片是独立的多条 interconnect 消息，按 `i` 升序串行发送（调用方等上一片成功再发下一片）。
//!   接收端能容忍乱序与重复，但整条链要在 6 秒内（`CHUNK_TIMEOUT_MS`，从建链起算）收齐。
//!
//! 原文是什么就发什么：这里不做 JSON 重新序列化、不裁剪、不美化，只把字符串原样切段。

use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;

use crate::schedule::{now_ms, PROTOCOL};

/// 整包 UTF-8 字节数超过这个值才分片（与手机端「整包 > 16 KB」一致）
pub const WHOLE_LIMIT_BYTES: usize = 16 * 1024;
/// 每片原文的 UTF-8 字节上限（手机端 3 KB 一段）
pub const SLICE_BYTES: usize = 3 * 1024;
/// 分片信封的 action
pub const CHUNK_ACTION: &str = "chunk";

/// 一次推送要发的消息（已序列化成可直接交给 `send_qaic_message` 的文本）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// 整包一条（小课表；老 rpk 也能收）
    Whole(String),
    /// 分片信封，已按 `i` 升序排好
    Chunks(Vec<String>),
}

/// JS 的 `String.prototype.length`：UTF-16 码元数（不是字节数，也不是 `chars().count()`）
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// 按字符边界把原文切成每片 UTF-8 字节数 ≤ `max_bytes` 的片段。
///
/// 不会把一个多字节字符（含 emoji 这种 4 字节、在 UTF-16 里占两个码元的字符）切到两片里；
/// 单个字符本身就超限时也会独占一片继续前进，不会卡住，也不会吐空片。
pub fn split_utf8(text: &str, max_bytes: usize) -> Vec<&str> {
    let limit = max_bytes.max(1);
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut end = 0usize;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if idx > start && next - start > limit {
            out.push(&text[start..idx]);
            start = idx;
        }
        end = next;
    }
    if end > start {
        out.push(&text[start..end]);
    }
    out
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".to_string();
    }
    let mut buf = Vec::new();
    while n > 0 {
        buf.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    buf.reverse();
    String::from_utf8(buf).expect("base36 数字只含 ASCII")
}

/// 生成一次推送的分片 id：`ab` + 时间戳 base36 + 自增序号 base36。
///
/// 接收端只要求非空字符串且同一包各片一致；序号保证同一毫秒内的两次推送（例如
/// 手环自动拉取与用户点击同时发生）也不会共用 id。用 32 位原子量，wasm32 可移植。
pub fn new_chunk_id() -> String {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ab{}{}", base36(now_ms()), base36(seq as u64))
}

/// 拼一片分片信封并序列化成消息文本。
pub fn chunk_envelope(
    id: &str,
    index: usize,
    count: usize,
    total_utf16: usize,
    text: &str,
) -> String {
    json!({
        "protocol": PROTOCOL,
        "action": CHUNK_ACTION,
        "chunk": { "id": id, "i": index, "n": count, "total": total_utf16 },
        "text": text,
    })
    .to_string()
}

/// 决定整包还是分片，并生成要逐条发送的消息。
///
/// `chunk_id` 只在分片时使用；整包分支原样返回 `text`（一个字节都不动）。
pub fn encode_outgoing(text: &str, chunk_id: &str) -> Outgoing {
    if text.len() <= WHOLE_LIMIT_BYTES {
        return Outgoing::Whole(text.to_string());
    }
    let slices = split_utf8(text, SLICE_BYTES);
    debug_assert!(
        slices.len() >= 2,
        "超过 16 KB 的原文按 3 KB 切片必然多于一片"
    );
    let count = slices.len();
    let total = utf16_len(text);
    let messages = slices
        .into_iter()
        .enumerate()
        .map(|(i, part)| chunk_envelope(chunk_id, i, count, total, part))
        .collect();
    Outgoing::Chunks(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    use serde_json::Value;

    fn parse(msg: &str) -> Value {
        serde_json::from_str(msg).expect("分片信封必须是合法 JSON")
    }

    /// 按手环端 acceptChunk 的规则模拟收片：校验信封字段、按 i 落位（允许乱序/重复），
    /// 最后按 JS `text.length`（UTF-16 码元数）核对 total。返回拼好的原文。
    fn simulate_receiver(messages: &[String], feed_order: &[usize]) -> Result<String, String> {
        let mut session: Option<(String, usize, usize, Vec<Option<String>>)> = None;
        for &idx in feed_order {
            let v = parse(&messages[idx]);
            if v.get("protocol").and_then(Value::as_str) != Some(PROTOCOL) {
                return Err("protocol 不对".into());
            }
            if v.get("action").and_then(Value::as_str) != Some(CHUNK_ACTION) {
                return Err("action 不对".into());
            }
            let meta = v
                .get("chunk")
                .and_then(Value::as_object)
                .ok_or("缺 chunk 对象")?;
            let id = meta
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let n = meta.get("n").and_then(Value::as_u64).ok_or("缺 n")? as usize;
            let i = meta.get("i").and_then(Value::as_u64).ok_or("缺 i")? as usize;
            let total = meta
                .get("total")
                .and_then(Value::as_u64)
                .ok_or("缺 total")? as usize;
            let text = v
                .get("text")
                .and_then(Value::as_str)
                .ok_or("缺 text 字符串")?
                .to_string();
            if id.is_empty() || n == 0 || i >= n {
                return Err("坏信封".into());
            }
            match &mut session {
                None => {
                    session = Some((id, n, total, {
                        let mut parts = vec![None; n];
                        parts[i] = Some(text);
                        parts
                    }))
                }
                Some((sid, sn, stotal, parts)) => {
                    if *sid != id || *sn != n || *stotal != total {
                        return Err("同一链的元数据不一致".into());
                    }
                    parts[i] = Some(text); // 重复片直接覆盖
                }
            }
        }
        let (_, n, total, parts) = session.ok_or("没有任何片")?;
        let mut joined = String::new();
        for part in parts.into_iter().take(n) {
            joined.push_str(&part.ok_or("缺片")?);
        }
        if total > 0 && utf16_len(&joined) != total {
            return Err(format!("分片不完整 {}/{} 字符", utf16_len(&joined), total));
        }
        Ok(joined)
    }

    #[test]
    fn small_payload_stays_a_single_whole_message() {
        let text = r#"{"protocol":"nexio.schedule","version":4,"action":"replace","courses":[{"name":"高等数学"}]}"#;
        assert_eq!(
            encode_outgoing(text, "ab-test"),
            Outgoing::Whole(text.to_string())
        );
    }

    #[test]
    fn threshold_is_strictly_over_16_kib() {
        let exact = "a".repeat(WHOLE_LIMIT_BYTES);
        assert_eq!(
            encode_outgoing(&exact, "id"),
            Outgoing::Whole(exact.clone())
        );

        let over = "a".repeat(WHOLE_LIMIT_BYTES + 1);
        let Outgoing::Chunks(messages) = encode_outgoing(&over, "id") else {
            panic!("超过 16 KB 应走分片");
        };
        // 16385 = 5 × 3072 + 1025
        assert_eq!(messages.len(), 6);
        let joined: String = messages
            .iter()
            .map(|m| parse(m)["text"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(joined, over);
        for m in &messages {
            let v = parse(m);
            assert_eq!(v["chunk"]["n"].as_u64(), Some(6));
            assert_eq!(
                v["chunk"]["total"].as_u64(),
                Some(WHOLE_LIMIT_BYTES as u64 + 1)
            );
            let part = v["text"].as_str().unwrap();
            assert!(!part.is_empty());
            assert!(part.len() <= SLICE_BYTES, "片 {} 字节超过 3 KB", part.len());
        }
    }

    #[test]
    fn receiver_reassembles_realistic_large_schedule() {
        // 模拟正常 20–30 KB 的 v4.2 课表：大量中文课程 + 时间表 + 假期
        let mut courses = Vec::new();
        for i in 0..90 {
            let teacher = ["张老师", "李老师", "王教授"][i % 3];
            courses.push(json!({
                "name": format!("{}{}", ["高等数学", "大学物理", "线性代数", "程序设计基础"][i % 4], i),
                "location": format!("{}{:03}", ["第一教学楼", "实验楼B座"][i % 2], i + 100),
                "teacher": teacher,
                "dayOfWeek": (i % 7) + 1,
                "startSection": (i % 5) + 1,
                "endSection": (i % 5) + 2,
                "startWeek": 1,
                "endWeek": 16,
                "weekType": i % 3,
                "selectedWeeks": [],
                "isCustomTime": false,
            }));
        }
        let body = json!({
            "protocol": PROTOCOL,
            "version": 4,
            "action": "replace",
            "sentAt": 1798425600000u64,
            "schedule_name": "2026 秋季学期",
            "settings": {"class_start_time": "2026/09/01", "total_weeks": 20, "current_week": 5},
            "courses": courses,
            "holidays": [{"date": "2026-10-01", "endDate": "2026-10-07", "name": "国庆节", "type": 0}],
            "overrides": [],
        });
        let text = body.to_string();
        assert!(
            text.len() > WHOLE_LIMIT_BYTES,
            "样例只有 {} 字节",
            text.len()
        );
        let Outgoing::Chunks(messages) = encode_outgoing(&text, "c1a2b3") else {
            panic!("大课表应走分片");
        };
        assert!(messages.len() > 5);
        let total = utf16_len(&text) as u64;
        let mut joined = String::new();
        for (idx, msg) in messages.iter().enumerate() {
            let v = parse(msg);
            assert_eq!(v["protocol"].as_str(), Some("nexio.schedule"));
            assert_eq!(v["action"].as_str(), Some("chunk"));
            assert_eq!(v["chunk"]["id"].as_str(), Some("c1a2b3"));
            assert_eq!(v["chunk"]["i"].as_u64(), Some(idx as u64));
            assert_eq!(v["chunk"]["n"].as_u64(), Some(messages.len() as u64));
            assert_eq!(v["chunk"]["total"].as_u64(), Some(total));
            let part = v["text"].as_str().unwrap();
            assert!(!part.is_empty() && part.len() <= SLICE_BYTES);
            joined.push_str(part);
        }
        assert_eq!(joined, text, "拼回来的原文必须逐字节一致");
        assert_eq!(
            serde_json::from_str::<Value>(&joined).unwrap(),
            body,
            "拼回后仍是同一份课表 JSON"
        );
        assert_eq!(
            simulate_receiver(&messages, &(0..messages.len()).collect::<Vec<_>>()).unwrap(),
            text
        );
    }

    #[test]
    fn non_bmp_characters_use_utf16_length_and_are_never_split() {
        // 每段含 emoji（4 UTF-8 字节 / 2 UTF-16 码元）、CJK 与需要转义的字符
        let unit = "课😀A\"\\\n𝄞汉";
        let mut text = String::new();
        while text.len() <= WHOLE_LIMIT_BYTES + 500 {
            text.push_str(unit);
        }
        let scalar_count = text.chars().count();
        let utf16 = text.encode_utf16().count();
        assert_ne!(utf16, scalar_count, "emoji 必须让 UTF-16 长度与标量数不同");
        assert_ne!(utf16, text.len(), "也不能用 UTF-8 字节数");
        assert_eq!(utf16_len(&text), utf16);

        let Outgoing::Chunks(messages) = encode_outgoing(&text, "ab-emoji") else {
            panic!("应走分片");
        };
        let mut joined = String::new();
        for msg in &messages {
            let v = parse(msg);
            assert_eq!(v["chunk"]["total"].as_u64(), Some(utf16 as u64));
            let part = v["text"].as_str().unwrap();
            assert!(!part.is_empty());
            assert!(part.len() <= SLICE_BYTES, "按 UTF-8 字节限长");
            assert!(part.chars().count() > 0);
            joined.push_str(part);
        }
        assert_eq!(joined, text);
        assert_eq!(joined.encode_utf16().count(), utf16);
        assert_eq!(joined.matches('😀').count(), text.matches('😀').count());
        assert_eq!(joined.matches('𝄞').count(), text.matches('𝄞').count());
    }

    #[test]
    fn split_utf8_edges() {
        assert!(split_utf8("", SLICE_BYTES).is_empty());
        assert_eq!(split_utf8("abc", SLICE_BYTES), vec!["abc"]);

        let exact = "a".repeat(SLICE_BYTES);
        assert_eq!(split_utf8(&exact, SLICE_BYTES), vec![exact.as_str()]);
        let over = "a".repeat(SLICE_BYTES + 1);
        assert_eq!(
            split_utf8(&over, SLICE_BYTES),
            vec![&over[..SLICE_BYTES], &over[SLICE_BYTES..]]
        );

        // 不拆多字节字符：2 个汉字 6 字节，上限 4 → 每片一个
        assert_eq!(split_utf8("汉字", 4), vec!["汉", "字"]);
        // 单字符本身超限也要前进（最终整包分片用的是 3072，不会走到这里，但函数本身得稳）
        assert_eq!(split_utf8("汉字", 2), vec!["汉", "字"]);
        assert_eq!(split_utf8("😀😀", 4), vec!["😀", "😀"]);
        assert_eq!(split_utf8("😀😀", 3), vec!["😀", "😀"]);

        // 任意混合内容：重拼无损、无空片、每片不超限
        let mixed = "a汉😀b𝄞c\n\"\\".repeat(900);
        let pieces = split_utf8(&mixed, SLICE_BYTES);
        assert!(pieces.len() > 1);
        assert!(pieces
            .iter()
            .all(|p| !p.is_empty() && p.len() <= SLICE_BYTES));
        assert_eq!(pieces.concat(), mixed);
    }

    #[test]
    fn utf16_len_matches_javascript_string_length() {
        assert_eq!(utf16_len(""), 0);
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("课程表"), 3);
        assert_eq!(utf16_len("😀"), 2); // 代理对
        assert_eq!(utf16_len("𝄞"), 2);
        assert_eq!(utf16_len("课😀a"), 4);
    }

    #[test]
    fn envelope_has_exact_wire_shape_and_round_trips_text() {
        let part = "{\"name\":\"高等数学\\n第1节\",\"note\":\"emoji 😀\"}";
        let msg = chunk_envelope("c1a2b3", 2, 7, 21345, part);
        let v = parse(&msg);
        let top: HashSet<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(top, HashSet::from(["protocol", "action", "chunk", "text"]));
        assert_eq!(v["protocol"], "nexio.schedule");
        assert_eq!(v["action"], "chunk");
        let meta = v["chunk"].as_object().unwrap();
        let keys: HashSet<&str> = meta.keys().map(String::as_str).collect();
        assert_eq!(keys, HashSet::from(["id", "i", "n", "total"]));
        assert_eq!(v["chunk"]["id"], "c1a2b3");
        assert_eq!(v["chunk"]["i"], 2);
        assert_eq!(v["chunk"]["n"], 7);
        assert_eq!(v["chunk"]["total"], 21345);
        assert_eq!(
            v["text"].as_str(),
            Some(part),
            "引号、反斜杠、换行、emoji 都要原样还原"
        );
    }

    #[test]
    fn every_envelope_stays_well_under_transport_limit_with_worst_case_escapes() {
        // 全是引号/反斜杠/emoji 的原文：信封里的转义最多，仍必须远小于 16 KB（蓝牙单条限制）
        for unit in ["\"", "\\", "课", "😀", "𝄞"] {
            let text = unit.repeat(WHOLE_LIMIT_BYTES / unit.len() + 1);
            let Outgoing::Chunks(messages) = encode_outgoing(&text, "id") else {
                panic!("{unit:?} 重复后应超过阈值");
            };
            for msg in &messages {
                assert!(
                    msg.len() < WHOLE_LIMIT_BYTES,
                    "单片信封 {} 字节，过大",
                    msg.len()
                );
                assert!(parse(msg)["text"].as_str().unwrap().len() <= SLICE_BYTES);
            }
        }
    }

    #[test]
    fn receiver_tolerates_out_of_order_and_duplicate_slices() {
        let text = format!(
            "{{\"courses\":[{}]}}",
            vec!["\"高等数学😀\""; 900].join(",")
        );
        assert!(text.len() > WHOLE_LIMIT_BYTES);
        let Outgoing::Chunks(messages) = encode_outgoing(&text, "ab-order") else {
            panic!("应走分片");
        };
        let n = messages.len();
        // 倒序送达 + 第一片重发两次 + 最后一片乱序插入：手环端按 i 落位、重复覆盖，结果不变
        let mut order: Vec<usize> = (0..n).rev().collect();
        order.insert(0, 0);
        order.push(0);
        order.push(n - 1);
        assert_eq!(simulate_receiver(&messages, &order).unwrap(), text);
    }

    #[test]
    fn receiver_rejects_wrong_total_so_we_must_not_confuse_units() {
        // 反证：若把 total 错写成 UTF-8 字节数，手环端会报「分片不完整」——这正是本模块要避免的
        let text = "😀".repeat(7000); // 28000 字节、14000 UTF-16 码元、7000 字符
        assert!(text.len() > WHOLE_LIMIT_BYTES);
        let Outgoing::Chunks(messages) = encode_outgoing(&text, "ab-units") else {
            panic!("应走分片");
        };
        let v = parse(&messages[0]);
        assert_eq!(v["chunk"]["total"].as_u64(), Some(14000));
        assert_ne!(v["chunk"]["total"].as_u64(), Some(text.len() as u64));
        // 换成字节数就会对不上
        let bad: Vec<String> = messages
            .iter()
            .map(|m| {
                let mut v = parse(m);
                v["chunk"]["total"] = json!(text.len());
                v.to_string()
            })
            .collect();
        assert!(simulate_receiver(&bad, &(0..bad.len()).collect::<Vec<_>>()).is_err());
        assert_eq!(
            simulate_receiver(&messages, &(0..messages.len()).collect::<Vec<_>>()).unwrap(),
            text
        );
    }

    #[test]
    fn chunk_ids_are_unique_and_plain_alphanumeric() {
        let mut seen = HashSet::new();
        for _ in 0..200 {
            let id = new_chunk_id();
            assert!(id.starts_with("ab"));
            assert!(id.len() > 2);
            assert!(id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
            assert!(seen.insert(id), "id 不应重复");
        }
    }

    #[test]
    fn base36_digits() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(1), "1");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
        assert_eq!(base36(71), "1z");
        assert_eq!(base36(1295), "zz");
        assert_eq!(base36(1296), "100");
    }
}
