//! 设备发现、手环消息接收注册与课表推送

use crate::schedule::PROTOCOL;
use crate::state;
use astrobox_ng_wit::astrobox::psys_host_v4;
use serde_json::Value;

/// 手环端课程表快应用的包名（两端 interconnect 对端必须一致）
pub const BAND_PKG: &str = "com.haooz.chedule";

pub async fn connected_devices() -> Vec<psys_host_v4::device::DeviceInfo> {
    psys_host_v4::device::get_connected_device_list().await
}

/// 为所有已连接设备注册 interconnect 接收，
/// 这样手环端课程表应用打开后发来的 action=request 会被推给本插件。
pub async fn register_recv_on_connected_devices() {
    for d in connected_devices().await {
        let already = {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            if st.registered_devices.iter().any(|a| a == &d.addr) {
                true
            } else {
                st.registered_devices.push(d.addr.clone());
                false
            }
        };
        if already {
            continue;
        }
        match psys_host_v4::register::register_interconnect_recv(d.addr.clone(), BAND_PKG.to_string()).await {
            Ok(()) => tracing::info!("已注册手环消息接收：{} ({})", d.name, d.addr),
            Err(e) => {
                tracing::warn!("注册手环消息接收失败：{} ({}): {}", d.name, d.addr, e);
                // 回滚登记，下次（页面渲染 / 推送时）重试
                state::state()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .registered_devices
                    .retain(|a| a != &d.addr);
            }
        }
    }
}

/// 一次推送实际走的方式：整包一条，或分成了多少片
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Whole,
    Chunked(usize),
}

/// 把整表 JSON 发给一台设备：小课表整包一条；超过 16 KB 自动按协议 v4.1 分片。
///
/// 分片时等上一片 `send_qaic_message` 成功后再发下一片（手机端同样串行；手环端
/// `acceptChunk` 的 6 秒超时从建链起算，不能无故拖延）。任一片失败立即停止并报出
/// 是第几片——半包链会在手环端 6 秒后作废，下一次推送用新 id 重新开始。
async fn send_schedule(addr: &str, json: &str) -> Result<Sent, String> {
    match crate::chunk::encode_outgoing(json, &crate::chunk::new_chunk_id()) {
        crate::chunk::Outgoing::Whole(msg) => {
            psys_host_v4::interconnect::send_qaic_message(addr.to_string(), BAND_PKG.to_string(), msg)
                .await
                .map(|()| Sent::Whole)
                .map_err(|e| e.to_string())
        }
        crate::chunk::Outgoing::Chunks(messages) => {
            let count = messages.len();
            tracing::info!("课表较大（{} 字节），分 {count} 片推送到 {addr}", json.len());
            for (idx, msg) in messages.into_iter().enumerate() {
                if let Err(e) = psys_host_v4::interconnect::send_qaic_message(
                    addr.to_string(),
                    BAND_PKG.to_string(),
                    msg,
                )
                .await
                {
                    let at = idx + 1;
                    tracing::warn!("分片推送失败：{addr} 第 {at}/{count} 片：{e}");
                    return Err(format!("第 {at}/{count} 片发送失败：{e}"));
                }
            }
            tracing::info!("分片推送完成：{addr} 共 {count} 片");
            Ok(Sent::Chunked(count))
        }
    }
}

/// 单设备成功文案（整包保持原文案；分片时告诉用户大课表是分几片发出去的）
fn single_success(name: &str, sent: Sent) -> String {
    match sent {
        Sent::Whole => format!("已推送到「{name}」✓"),
        Sent::Chunked(n) => format!("已推送到「{name}」✓（大课表分 {n} 片发送）"),
    }
}

/// 批量推送里单台设备的成功文案
fn batch_success(name: &str, sent: Sent) -> String {
    match sent {
        Sent::Whole => format!("「{name}」成功"),
        Sent::Chunked(n) => format!("「{name}」成功（分 {n} 片）"),
    }
}

/// 把整表 JSON 推给所有已连接设备，返回给用户看的结果文案
pub async fn push_to_all(json: &str) -> String {
    let devices = connected_devices().await;
    if devices.is_empty() {
        return "未找到已连接的手环，请先在 AstroBox 中连接设备".into();
    }
    let mut ok = 0usize;
    let mut lines: Vec<String> = Vec::new();
    for d in &devices {
        match send_schedule(&d.addr, json).await {
            Ok(sent) => {
                ok += 1;
                lines.push(batch_success(&d.name, sent));
            }
            Err(e) => lines.push(format!("「{}」失败：{}", d.name, e)),
        }
    }
    format!("已推送到 {ok}/{} 台设备：{}", devices.len(), lines.join("；"))
}

/// 推送到指定设备（用户在下拉框选择的推送目标）
pub async fn push_to_device(addr: &str, name: &str, json: &str) -> String {
    match send_schedule(addr, json).await {
        Ok(sent) => single_success(name, sent),
        Err(e) => format!("推送到「{name}」失败：{e}"),
    }
}

/// 导出请求超时的定时器 payload 前缀（后面拼本次请求令牌）
pub const EXPORT_TIMEOUT_PREFIX: &str = "nexio_export_timeout:";
/// 等手环回包的时长：手环要先查缓存再回一包，给够时间
pub const EXPORT_TIMEOUT_MS: u64 = 12_000;

/// 向手环请求导出（提取）它本地缓存的整表：action=export
///
/// 与「推送到手环」相反方向 —— 这里是要手环手里的数据。手环端收到后把
/// 缓存里的 v4 整表原样回传（含 sentAt），本插件在 on_band_message 里接。
pub async fn request_export(addr: &str, name: &str) -> Result<(), String> {
    let req = serde_json::json!({
        "protocol": PROTOCOL,
        "version": 4,
        "action": "export",
        "reason": "astrobox-plugin",
        "sentAt": crate::schedule::now_ms(),
    });
    psys_host_v4::interconnect::send_qaic_message(
        addr.to_string(),
        BAND_PKG.to_string(),
        req.to_string(),
    )
    .await
    .map_err(|e| format!("向「{name}」发送获取请求失败：{e}"))
}

/// 快应用消息可能带的信封字段（由外往内依次尝试）
const MSG_WRAP_KEYS: [&str; 7] = ["data", "payload", "message", "msg", "body", "content", "text"];

/// 宿主把 interconnect 的二进制载荷编码成 hex 传过来时用的字段名
const MSG_HEX_KEYS: [&str; 3] = ["payloadHex", "payload_hex", "payloadhex"];

/// 解宿主转来的 hex 载荷：`{"addr":"..","payloadHex":"7b2270726f746f…"}`
///
/// 实机（AstroBox 日志 08:23:35）收到的就是这个形态，回包 56KB 的 hex 里
/// 是完整的 `{"protocol":"nexio.schedule","action":"export",…}`。只按 JSON
/// 信封剥是永远剥不出 protocol 的，消息会被整条丢掉。
/// 不是合法 hex / 不是 UTF-8 / 不是 JSON 时返回 None，让调用方继续找别的字段。
fn decode_hex_payload(s: &str) -> Option<Value> {
    let mut bytes = Vec::with_capacity(s.len() / 2);
    let mut hi: Option<u8> = None;
    for c in s.bytes() {
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        match hi {
            None => hi = Some(d),
            Some(h) => {
                bytes.push((h << 4) | d);
                hi = None;
            }
        }
    }
    if hi.is_some() || bytes.is_empty() {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    serde_json::from_str::<Value>(text.trim()).ok()
}

/// 剥掉传输层套的信封，取出真正的协议包
///
/// 手环端发消息走的是 `connect.send({ data: body })`，QAIC 桥接层会把 send 的
/// 参数整体序列化，于是插件端收到的字符串是 `{"data":{…}}` 或
/// `{"data":"{…}"}` —— 直接在顶层找 protocol 永远找不到，消息会被当成
/// 「非课表协议」丢掉（手环因此一直重试、插件一直等不到回包）。
/// 这里逐层往里剥，直到看到 protocol / action 为止，最多 4 层防病态嵌套。
fn unwrap_message(mut v: Value) -> Value {
    for _ in 0..4 {
        if v.get("protocol").is_some() || v.get("action").is_some() {
            return v;
        }
        let inner = match &v {
            Value::String(s) => serde_json::from_str::<Value>(s).ok(),
            Value::Object(map) => {
                let from_wrap = MSG_WRAP_KEYS
                    .iter()
                    .find_map(|k| map.get(*k))
                    .and_then(|inner| match inner {
                        Value::String(s) => serde_json::from_str::<Value>(s).ok(),
                        Value::Object(_) | Value::Array(_) => Some(inner.clone()),
                        _ => None,
                    });
                // 实机形态：宿主把二进制载荷 hex 化后放在 payloadHex
                from_wrap.or_else(|| {
                    MSG_HEX_KEYS
                        .iter()
                        .find_map(|k| map.get(*k).and_then(Value::as_str))
                        .and_then(decode_hex_payload)
                })
            }
            _ => None,
        };
        match inner {
            Some(next) => v = next,
            None => return v,
        }
    }
    v
}

/// 日志里截断长消息，避免把整张课表刷进日志
fn preview(s: &str) -> String {
    const MAX: usize = 240;
    if s.chars().count() <= MAX {
        return s.to_string();
    }
    let head: String = s.chars().take(MAX).collect();
    format!("{head}…（共 {} 字节）", s.len())
}

/// 手环消息入口：识别 action=request（自动回推整表）与 action=export（导出回包）
pub async fn on_band_message(payload: &str) {
    let Ok(v) = serde_json::from_str::<Value>(payload) else {
        tracing::info!("收到无法解析的手环消息：{}", preview(payload));
        return;
    };
    let v = unwrap_message(v);

    let protocol_ok = v
        .get("protocol")
        .and_then(Value::as_str)
        .map(|p| p == PROTOCOL)
        .unwrap_or(false);
    if !protocol_ok {
        tracing::info!("忽略手环消息（非课表协议）：{}", preview(payload));
        return;
    }

    match v.get("action").and_then(Value::as_str) {
        Some("request") => on_band_request().await,
        Some("export") => handle_export_response(&v).await,
        other => tracing::info!("忽略手环消息（未知 action={other:?}）：{}", preview(payload)),
    }
}

/// 手环要课表 → 把内存里的整表回推过去
async fn on_band_request() {
    tracing::info!("手环请求课表，自动推送");
    let json = state::state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .schedule_json
        .clone();
    if let Some(json) = json {
        let msg = push_to_all(&json).await;
        {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            st.push_status = format!("手环请求课表 → {msg}");
        }
        crate::ui::rerender();
    }
}

/// 手环对导出请求的回包：`{ action:"export", ok, error?, payload?: <v4 整表> }`
async fn handle_export_response(v: &Value) {
    let target = state::state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .export_target
        .clone()
        .unwrap_or_else(|| "手环".into());
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);

    if !ok {
        let error = v.get("error").and_then(Value::as_str).unwrap_or("unknown");
        tracing::warn!("手环导出失败：{error}");
        finish_export_failure(match error {
            "no_schedule" => format!("「{target}」里没有已缓存的课表：先在手机端推送一次，或导入文件后推送"),
            other => format!("「{target}」回传失败：{other}"),
        });
        return;
    }

    let Some(payload) = v.get("payload") else {
        finish_export_failure(format!("「{target}」的回包里缺少 payload"));
        return;
    };
    // payload 可能是对象、也可能是二次编码的字符串（不同设备/桥接实现不一）
    let payload_json = match unwrap_message(payload.clone()) {
        Value::String(s) => s,
        other => other.to_string(),
    };

    match crate::schedule::import_snapshot(&payload_json) {
        Ok(imported) => {
            let courses = imported.summary.courses;
            let holidays = imported.summary.holidays;
            let overrides = imported.summary.overrides;
            let overrides_note = if overrides > 0 {
                format!(" / {overrides} 天逐日覆盖")
            } else {
                String::new()
            };
            {
                let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
                st.schedule_json = Some(imported.json.clone());
                st.export_json = Some(imported.json);
                st.summary = Some(imported.summary);
                st.file_name = Some("手环课表快照".into());
                st.import_status = "已从手环获取 ✓".into();
                st.push_status.clear();
                st.exporting = false;
                st.export_status = format!(
                    "已从「{target}」获取课表 ✓（{courses} 门课程 / {holidays} 条假期{overrides_note}）\
                     —— 可保存为 JSON 文件，也可直接推送到其它手环"
                );
                if let Some(id) = st.export_timer.take() {
                    psys_host_v4::timer::clear_timer(id);
                }
            }
            tracing::info!("已从手环导出课表：{courses} 门课程");
            crate::ui::rerender();
        }
        Err(e) => finish_export_failure(format!("手环回传的课表无法解析：{e}")),
    }
}

/// 导出失败的统一收尾（清状态、取消超时定时器、提示用户）
fn finish_export_failure(message: String) {
    {
        let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        st.exporting = false;
        st.export_status = message;
        if let Some(id) = st.export_timer.take() {
            psys_host_v4::timer::clear_timer(id);
        }
    }
    crate::ui::rerender();
}

/// 导出超时（定时器事件）：只在令牌还对得上时才提示，避免迟到的旧请求打断新请求
pub async fn on_export_timeout(token: u64) {
    let timed_out = {
        let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        if !st.exporting || st.export_token != token {
            None
        } else {
            st.exporting = false;
            st.export_timer = None;
            let target = st.export_target.clone().unwrap_or_else(|| "手环".into());
            st.export_status = format!(
                "「{target}」没有回应：请先在手表上打开「课程表」应用（快应用的通道只在运行时通），再点一次「从手环获取课表」"
            );
            Some(())
        }
    };
    if timed_out.is_some() {
        tracing::warn!("等待手环导出回包超时");
        crate::ui::rerender();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(raw: &str) -> Value {
        unwrap_message(serde_json::from_str::<Value>(raw).expect("raw json"))
    }

    /// 桥接层没套信封时原样返回
    #[test]
    fn plain_packet_untouched() {
        let raw = json!({"protocol": "nexio.schedule", "version": 4, "action": "export"}).to_string();
        let v = parsed(&raw);
        assert_eq!(v.get("action").and_then(Value::as_str), Some("export"));
    }

    /// 手环 connect.send({data: body}) 经 QAIC 序列化后是 {"data":{...}}
    #[test]
    fn object_envelope_unwrapped() {
        let raw = json!({
            "data": {"protocol": "nexio.schedule", "version": 4, "action": "request"}
        })
        .to_string();
        let v = parsed(&raw);
        assert_eq!(v.get("protocol").and_then(Value::as_str), Some("nexio.schedule"));
        assert_eq!(v.get("action").and_then(Value::as_str), Some("request"));
    }

    /// data 里放的是 JSON 字符串（二次编码）也要能剥
    #[test]
    fn string_envelope_unwrapped() {
        let inner = json!({"protocol": "nexio.schedule", "action": "export", "ok": true}).to_string();
        let raw = json!({ "data": inner }).to_string();
        let v = parsed(&raw);
        assert_eq!(v.get("action").and_then(Value::as_str), Some("export"));
        assert_eq!(v.get("ok").and_then(Value::as_bool), Some(true));
    }

    /// 双层信封（桥接层 + 设备端各套一层）
    #[test]
    fn nested_envelope_unwrapped() {
        let raw = json!({
            "data": { "data": { "protocol": "nexio.schedule", "action": "request" } }
        })
        .to_string();
        let v = parsed(&raw);
        assert_eq!(v.get("action").and_then(Value::as_str), Some("request"));
    }

    /// 完全不相关的消息保持原样，别被误剥成空对象
    #[test]
    fn unrelated_message_kept() {
        let raw = json!({"type": "ping", "ts": 1}).to_string();
        let v = parsed(&raw);
        assert!(v.get("protocol").is_none());
        assert_eq!(v.get("type").and_then(Value::as_str), Some("ping"));
    }

    /// 导出回包里的 payload 若是字符串，应还原成可直接解析的 JSON 文本
    #[test]
    fn export_payload_string_becomes_json_text() {
        let body = json!({"protocol": "nexio.schedule", "courses": []}).to_string();
        let v = parsed(&json!({
            "data": {"protocol": "nexio.schedule", "action": "export", "ok": true, "payload": body}
        })
        .to_string());
        let payload = v.get("payload").expect("payload");
        let text = match unwrap_message(payload.clone()) {
            Value::String(s) => s,
            other => other.to_string(),
        };
        let back = serde_json::from_str::<Value>(&text).expect("payload json");
        assert_eq!(back.get("protocol").and_then(Value::as_str), Some("nexio.schedule"));
    }

    fn hex_of(s: &str) -> String {
        s.bytes().map(|b| format!("{b:02x}")).collect()
    }

    /// 实机形态：宿主把载荷 hex 化后放 payloadHex（AstroBox 日志 08:23:35）
    #[test]
    fn payload_hex_unwrapped() {
        let body = json!({
            "protocol": "nexio.schedule", "version": 4, "action": "export",
            "ok": true, "sentAt": 1795393414776u64
        })
        .to_string();
        let raw = json!({"addr": "20:25:CC:78:53:93", "payloadHex": hex_of(&body)}).to_string();
        let v = parsed(&raw);
        assert_eq!(v.get("protocol").and_then(Value::as_str), Some("nexio.schedule"));
        assert_eq!(v.get("action").and_then(Value::as_str), Some("export"));
        assert_eq!(v.get("ok").and_then(Value::as_bool), Some(true));
    }

    /// hex 可能是大写，也可能夹空白；整表（多课程）也要能完整还原
    #[test]
    fn payload_hex_tolerates_case_and_whitespace() {
        let body = json!({
            "protocol": "nexio.schedule", "version": 4, "action": "export", "ok": true,
            "payload": {
                "protocol": "nexio.schedule", "courses": [{"name": "高等数学"}, {"name": "大学物理"}],
                "holidays": [{"date": "2026-10-01", "name": "国庆"}]
            }
        })
        .to_string();
        let upper = hex_of(&body).to_uppercase();
        let raw = json!({"addr": "20:25:CC:78:53:93", "payloadHex": format!("{upper}\n")}).to_string();
        let v = parsed(&raw);
        assert_eq!(v.get("action").and_then(Value::as_str), Some("export"));
        let courses = v.pointer("/payload/courses").and_then(Value::as_array).expect("courses");
        assert_eq!(courses.len(), 2);
        assert_eq!(courses[1].get("name").and_then(Value::as_str), Some("大学物理"));
    }

    /// 不是 hex（比如二进制/乱码）时不能把消息吞掉，原样返回留给日志排查
    #[test]
    fn invalid_hex_leaves_message_intact() {
        let raw = json!({"addr": "20:25:CC:78:53:93", "payloadHex": "zzzz-not-hex"}).to_string();
        let v = parsed(&raw);
        assert!(v.get("protocol").is_none());
        assert_eq!(v.get("addr").and_then(Value::as_str), Some("20:25:CC:78:53:93"));
    }

    /// 解出来的内容是纯文本但非 JSON 时，也不能崩
    #[test]
    fn hex_non_json_ignored() {
        let raw = json!({"payloadHex": hex_of("hello band")}).to_string();
        let v = parsed(&raw);
        assert!(v.get("protocol").is_none());
        assert!(v.get("payloadHex").is_some());
    }

    /// 小课表成功文案不变；分片时明确告诉用户是大课表分片发的
    #[test]
    fn success_texts_cover_whole_and_chunked_push() {
        assert_eq!(single_success("手环A", Sent::Whole), "已推送到「手环A」✓");
        assert_eq!(
            single_success("手环A", Sent::Chunked(9)),
            "已推送到「手环A」✓（大课表分 9 片发送）"
        );
        assert_eq!(batch_success("手环A", Sent::Whole), "「手环A」成功");
        assert_eq!(batch_success("手环A", Sent::Chunked(9)), "「手环A」成功（分 9 片）");
    }
}
