//! 「新建课表」页面：全部用输入框填内容
//!
//! 所有字段都是宿主的原生 `INPUT` 元素（不是原生 Select/Slider，也不是弹窗输入）：
//! - 输入框用 `default-value`（非受控）渲染，边打字边把值存进插件状态，
//!   **不打字时重绘**，否则 React 会把值回滚、光标也会跳（这是之前「点了也输不进去」的根因）；
//! - 输入事件只监听 `INPUT` / `CHANGE`，不算 `CLICK`；行容器上不挂点击事件，
//!   避免点输入框时被父节点的重绘抢走焦点；
//! - 数字类字段宽容处理：一时半会打不成数字就先不动状态，等「生成课表」时再给出具体报错。
//!
//! 设计稿只做视觉参考：深色底 + 大圆角卡片 + 白色大字课程名 / 次要信息小字。

use crate::creator::{self, CourseDraft, ScheduleDraft};
use crate::state::{self, AppState, Page};
use crate::ui as kit;
use astrobox_ng_wit::astrobox::psys_host_v4::ui;

/// 输入事件：`nexio_input:<field>`（`event_payload` 里带 `value`）
pub const INPUT_PREFIX: &str = "nexio_input:";

const NORMAL_FG: &str = "#C8C8C8";

// ───────────────────────────── 字段表 ─────────────────────────────

struct FieldSpec {
    key: &'static str,
    label: &'static str,
    hint: &'static str,
}

const DRAFT_FIELDS: [FieldSpec; 9] = [
    FieldSpec {
        key: "name",
        label: "课表名称",
        hint: "例如：2026 秋季学期",
    },
    FieldSpec {
        key: "year",
        label: "开学日 · 年",
        hint: "四位年份，例如 2026",
    },
    FieldSpec {
        key: "month",
        label: "开学日 · 月",
        hint: "1–12",
    },
    FieldSpec {
        key: "day",
        label: "开学日 · 日",
        hint: "1–31（手环按开学日推算教学周）",
    },
    FieldSpec {
        key: "total_weeks",
        label: "总周数",
        hint: "1–30",
    },
    FieldSpec {
        key: "current_week",
        label: "当前周",
        hint: "推送时的教学周，1 起",
    },
    FieldSpec {
        key: "morning",
        label: "上午节数",
        hint: "0–10",
    },
    FieldSpec {
        key: "afternoon",
        label: "下午节数",
        hint: "0–10",
    },
    FieldSpec {
        key: "evening",
        label: "晚上节数",
        hint: "0–10",
    },
];

const COURSE_FIELDS: [FieldSpec; 11] = [
    FieldSpec {
        key: "c_name",
        label: "课程名称",
        hint: "必填，例如：高等数学",
    },
    FieldSpec {
        key: "c_location",
        label: "上课地点",
        hint: "可留空，例如：A101",
    },
    FieldSpec {
        key: "c_teacher",
        label: "任课教师",
        hint: "可留空，例如：张老师",
    },
    FieldSpec {
        key: "c_day",
        label: "星期",
        hint: "1–7 或 周一…周日",
    },
    FieldSpec {
        key: "c_start_sec",
        label: "开始节",
        hint: "全局节次，从上午第一节数起",
    },
    FieldSpec {
        key: "c_end_sec",
        label: "结束节",
        hint: "不小于开始节",
    },
    FieldSpec {
        key: "c_start_week",
        label: "起始周",
        hint: "1 起，且不超过总周数",
    },
    FieldSpec {
        key: "c_end_week",
        label: "结束周",
        hint: "不小于起始周",
    },
    FieldSpec {
        key: "c_week_type",
        label: "周类型",
        hint: "每周 / 单周 / 双周（也可填 0 / 1 / 2）",
    },
    FieldSpec {
        key: "c_custom_start",
        label: "自定义开始时间",
        hint: "HH:MM，留空表示按节次时间",
    },
    FieldSpec {
        key: "c_custom_end",
        label: "自定义结束时间",
        hint: "HH:MM，和开始时间一起填",
    },
];

/// 字段当前的文本值（渲染输入框用）
pub fn field_text(field: &str, st: &AppState) -> String {
    let d = &st.draft;
    let course = st.editing_course.and_then(|i| d.courses.get(i));
    match field {
        "name" => d.name.clone(),
        "year" => d.start_year.to_string(),
        "month" => d.start_month.to_string(),
        "day" => d.start_day.to_string(),
        "total_weeks" => d.total_weeks.to_string(),
        "current_week" => d.current_week.to_string(),
        "morning" => d.morning.to_string(),
        "afternoon" => d.afternoon.to_string(),
        "evening" => d.evening.to_string(),
        "c_name" => course.map(|c| c.name.clone()).unwrap_or_default(),
        "c_location" => course.map(|c| c.location.clone()).unwrap_or_default(),
        "c_teacher" => course.map(|c| c.teacher.clone()).unwrap_or_default(),
        "c_day" => course.map(|c| c.day_of_week.to_string()).unwrap_or_default(),
        "c_start_sec" => course.map(|c| c.start_section.to_string()).unwrap_or_default(),
        "c_end_sec" => course.map(|c| c.end_section.to_string()).unwrap_or_default(),
        "c_start_week" => course.map(|c| c.start_week.to_string()).unwrap_or_default(),
        "c_end_week" => course.map(|c| c.end_week.to_string()).unwrap_or_default(),
        "c_week_type" => course.map(|c| c.week_type.to_string()).unwrap_or_default(),
        "c_custom_start" => course.map(|c| c.custom_start.clone()).unwrap_or_default(),
        "c_custom_end" => course.map(|c| c.custom_end.clone()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn clamp_courses(d: &mut ScheduleDraft) {
    // 开学日：月份先夹住，日再按当月天数收（切到 2 月时 31 号要退回 28/29）
    d.start_year = d.start_year.clamp(2000, 2100);
    d.start_month = d.start_month.clamp(1, 12);
    let max_day = creator::days_in_month(d.start_year, d.start_month);
    d.start_day = d.start_day.clamp(1, max_day);

    let total_sections = d.total_sections().max(1);
    let total_weeks = d.total_weeks.max(1);
    d.current_week = d.current_week.min(total_weeks).max(1);
    for c in d.courses.iter_mut() {
        c.end_section = c
            .end_section
            .min(total_sections)
            .max(c.start_section.min(total_sections));
        c.start_section = c.start_section.min(c.end_section).max(1);
        c.end_week = c.end_week.min(total_weeks).max(1);
        c.start_week = c.start_week.min(c.end_week).max(1);
        c.week_type = c.week_type.min(2);
    }
}

/// 只取前 7 位有效数字字符串的整数解析（容忍中文数字写法交给别的分支）
fn parse_u32(raw: &str) -> Option<u32> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<u32>().ok()
}

/// 「星期」：接受 1–7、周一…周日、星期X、一…日
pub fn parse_weekday(raw: &str) -> Option<u32> {
    let t = raw
        .trim()
        .trim_start_matches('周')
        .trim_start_matches("星期")
        .trim();
    if let Some(n) = parse_u32(t) {
        return (1..=7).contains(&n).then_some(n);
    }
    let names = ["一", "二", "三", "四", "五", "六", "日"];
    names
        .iter()
        .position(|n| *n == t || format!("{n}天") == t)
        .map(|i| i as u32 + 1)
}

/// 「周类型」：接受 0/1/2、每周/全周/单周/双周、单/双
pub fn parse_week_type(raw: &str) -> Option<u32> {
    let t = raw.trim();
    match t {
        "0" | "每周" | "全周" | "全" | "每" => Some(0),
        "1" | "单周" | "单" => Some(1),
        "2" | "双周" | "双" => Some(2),
        _ => None,
    }
}

/// 把输入框里的文本写进草稿。
///
/// 数字类字段在「暂时还不是数字」时静默忽略（正在打字），真正合法才落值；
/// 只有结构性错误（还不知道是哪门课等）才返回错误文案。
pub fn apply_input(field: &str, raw: &str, st: &mut AppState) -> Option<String> {
    let v = raw.to_string();
    if field.starts_with("c_") {
        let Some(idx) = st.editing_course else {
            return Some("没有正在编辑的课程".into());
        };
        if idx >= st.draft.courses.len() {
            return Some("没有正在编辑的课程".into());
        }
    }

    match field {
        "name" => st.draft.name = v.trim().to_string(),
        "year" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.start_year = n.clamp(2000, 2100) as i32;
            }
        }
        "month" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.start_month = n.clamp(1, 12);
            }
        }
        "day" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.start_day = n.clamp(1, 31);
            }
        }
        "total_weeks" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.total_weeks = n.clamp(1, 30);
            }
        }
        "current_week" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.current_week = n.clamp(1, st.draft.total_weeks.max(1));
            }
        }
        "morning" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.morning = n.min(10);
            }
        }
        "afternoon" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.afternoon = n.min(10);
            }
        }
        "evening" => {
            if let Some(n) = parse_u32(&v) {
                st.draft.evening = n.min(10);
            }
        }
        _ => {
            let idx = st.editing_course.unwrap_or(0);
            let total_sections = st.draft.total_sections().max(1);
            let total_weeks = st.draft.total_weeks.max(1);
            let Some(c) = st.draft.courses.get_mut(idx) else {
                return Some("没有正在编辑的课程".into());
            };
            match field {
                "c_name" => c.name = v.trim().to_string(),
                "c_location" => c.location = v.trim().to_string(),
                "c_teacher" => c.teacher = v.trim().to_string(),
                "c_day" => {
                    if let Some(n) = parse_weekday(&v) {
                        c.day_of_week = n;
                    }
                }
                "c_start_sec" => {
                    if let Some(n) = parse_u32(&v) {
                        c.start_section = n.clamp(1, total_sections);
                        if c.end_section < c.start_section {
                            c.end_section = c.start_section;
                        }
                    }
                }
                "c_end_sec" => {
                    if let Some(n) = parse_u32(&v) {
                        c.end_section = n.clamp(1, total_sections);
                        if c.start_section > c.end_section {
                            c.start_section = c.end_section;
                        }
                    }
                }
                "c_start_week" => {
                    if let Some(n) = parse_u32(&v) {
                        c.start_week = n.clamp(1, total_weeks);
                        if c.end_week < c.start_week {
                            c.end_week = c.start_week;
                        }
                    }
                }
                "c_end_week" => {
                    if let Some(n) = parse_u32(&v) {
                        c.end_week = n.clamp(1, total_weeks);
                        if c.start_week > c.end_week {
                            c.start_week = c.end_week;
                        }
                    }
                }
                "c_week_type" => {
                    if let Some(n) = parse_week_type(&v) {
                        c.week_type = n;
                    }
                }
                // 时间允许「打到一半」，最终由 build_json 校验
                "c_custom_start" => c.custom_start = v.trim().to_string(),
                "c_custom_end" => c.custom_end = v.trim().to_string(),
                _ => return Some(format!("未知字段：{field}")),
            }
        }
    }
    clamp_courses(&mut st.draft);
    None
}

/// 从宿主事件载荷里取输入框的值。
///
/// 宿主把事件序列化成 JSON，形如
/// `{"type":"input","clientX":0,…,"value":"高等数学","checked":false}`，
/// 只有输入框这类带 `value` 的元素才会带 `value` 字段。
pub fn extract_value(payload: &str) -> Option<String> {
    let text = payload.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(serde_json::Value::String(s)) = map.get("value") {
            return Some(s.clone());
        }
        // 少数宿主版本把值放在 data 信封里
        if let Some(serde_json::Value::Object(inner)) = map.get("data") {
            if let Some(serde_json::Value::String(s)) = inner.get("value") {
                return Some(s.clone());
            }
        }
        return None;
    }
    // 不是 JSON：当成裸文本处理（兼容只发 value 的宿主）
    Some(text.to_string())
}

// ───────────────────────────── 组件 ─────────────────────────────

/// 一个输入框（非受控：用 default-value 渲染，边打字不回滚）
fn input_element(field: &str, value: &str, placeholder: &str) -> ui::Element {
    ui::Element::new(ui::ElementType::Input, None)
        .width_full()
        .height(40)
        .radius(12)
        .bg(kit::CARD_HI)
        .text_color(kit::WHITE)
        .prop("type", "text")
        .prop("default-value", value)
        .prop("placeholder", placeholder)
        .on(ui::Event::Input, &format!("{INPUT_PREFIX}{field}"))
        .on(ui::Event::Change, &format!("{INPUT_PREFIX}{field}"))
}

/// 「标签 + 输入框 + 说明」的一行；容器不加点击事件（否则会抢走输入框焦点）
fn field_row(spec: &FieldSpec, st: &AppState) -> ui::Element {
    let value = field_text(spec.key, st);
    ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full()
        .gap(6)
        .margin_top(10)
        .child(kit::text(spec.label, 12, NORMAL_FG))
        .child(input_element(spec.key, &value, spec.hint))
        .child(kit::text(spec.hint, 10, kit::MUTED))
}

fn hint_line(text: &str) -> ui::Element {
    kit::text(text, 11, kit::MUTED)
}

/// 顶部「返回」按钮
fn back_button(label: &str, event_id: &str) -> ui::Element {
    ui::Element::new(ui::ElementType::Button, Some(label))
        .on(ui::Event::Click, event_id)
        .width(104)
        .height(34)
        .bg(kit::CARD)
        .radius(14)
        .size(12)
        .text_color(kit::MUTED)
}

/// 页面外壳：固定背景 + 内边距，内容放进可纵向滚动的区域
fn shell(body: ui::Element) -> ui::Element {
    ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full()
        .height_full()
        .bg(kit::BG)
        .padding(16)
        .child(
            ui::Element::new(ui::ElementType::ScrollArea, None)
                .width_full()
                .height_full()
                .prop("overflow-y", "auto")
                .child(body),
        )
}

// ───────────────────────────── 页面 ─────────────────────────────

/// 课表草稿页：基本信息（输入框）+ 课程列表
pub fn build_draft_page() -> ui::Element {
    let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
    let d = &st.draft;

    let mut root = ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full();

    root = root.child(
        ui::Element::new(ui::ElementType::Div, None)
            .flex()
            .flex_direction(ui::FlexDirection::Row)
            .align_center()
            .width_full()
            .gap(10)
            .margin_bottom(12)
            .child(back_button("← 首页", crate::ui::EVENT_BACK_HOME))
            .child(kit::text("新建课表", 18, kit::WHITE)),
    );

    // ── 基本信息 ──
    let mut info = kit::card().child(kit::text("基本信息", 16, kit::WHITE));
    for spec in DRAFT_FIELDS.iter() {
        info = info.child(field_row(spec, &st));
    }
    info = info.child(
        hint_line(&format!(
            "每天共 {} 节：第 1 节 {}",
            d.total_sections(),
            d.section_time(1).unwrap_or_else(|| "—".into())
        ))
        .margin_top(10),
    );
    root = root.child(info.margin_bottom(12));

    // ── 课程列表 ──
    let mut courses = kit::card().child(kit::text(
        &format!("课程（{} 门）", d.courses.len()),
        16,
        kit::WHITE,
    ));
    if d.courses.is_empty() {
        courses = courses.child(hint_line("还没有课程，点下面的「+ 添加课程」"));
    }
    for (i, c) in d.courses.iter().enumerate() {
        let title = if c.name.trim().is_empty() {
            format!("未命名课程 {}", i + 1)
        } else {
            c.name.clone()
        };
        let detail = c.detail_line(d.total_sections());
        // 左侧可点（打开编辑）、右侧删除：兄弟节点，避免点删除顺带触发整行
        courses = courses.child(
            ui::Element::new(ui::ElementType::Div, None)
                .flex()
                .flex_direction(ui::FlexDirection::Row)
                .align_center()
                .width_full()
                .bg(kit::BG)
                .radius(18)
                .padding(14)
                .gap(10)
                .margin_top(8)
                .child(
                    ui::Element::new(ui::ElementType::Div, None)
                        .flex()
                        .flex_direction(ui::FlexDirection::Column)
                        .gap(4)
                        .flex_grow(1.0)
                        .on(
                            ui::Event::Click,
                            &format!("{}{i}", crate::ui::EVENT_OPEN_COURSE_PREFIX),
                        )
                        .child(kit::text(&title, 18, kit::WHITE))
                        .child(kit::text(&detail, 11, kit::MUTED)),
                )
                .child(
                    ui::Element::new(ui::ElementType::Button, Some("删除"))
                        .on(
                            ui::Event::Click,
                            &format!("{}{i}", crate::ui::EVENT_DELETE_COURSE_PREFIX),
                        )
                        .width(64)
                        .height(32)
                        .bg(kit::RED)
                        .radius(14)
                        .size(12)
                        .text_color(kit::WHITE),
                ),
        );
    }
    root = root.child(courses.margin_bottom(12));

    root = root.child(kit::action_button(
        "+ 添加课程",
        crate::ui::EVENT_ADD_COURSE,
        kit::CARD,
    ));

    if !st.draft_status.is_empty() {
        root = root.child(
            kit::card()
                .margin_top(12)
                .child(kit::text("状态", 14, kit::WHITE))
                .child(kit::text(&st.draft_status, 12, kit::MUTED)),
        );
    }

    root = root
        .child(
            kit::action_button(
                "生成课表并载入",
                crate::ui::EVENT_BUILD_SCHEDULE,
                kit::BLUE,
            )
            .margin_top(12),
        )
        .child(
            kit::text(
                "生成后会回到首页，可「推送到手环」或「保存 JSON 文件」；设置只保存在插件内存里。",
                11,
                kit::MUTED,
            )
            .margin_top(8),
        );

    shell(root)
}

/// 单门课程编辑页（全部输入框）
pub fn build_course_page() -> ui::Element {
    let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
    let d = &st.draft;
    let idx = st.editing_course.unwrap_or(0);
    let course: CourseDraft = d.courses.get(idx).cloned().unwrap_or_default();

    let mut root = ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full();

    root = root.child(
        ui::Element::new(ui::ElementType::Div, None)
            .flex()
            .flex_direction(ui::FlexDirection::Row)
            .align_center()
            .width_full()
            .gap(10)
            .margin_bottom(12)
            .child(back_button("← 课表", crate::ui::EVENT_BACK_DRAFT))
            .child(kit::text(
                &format!("第 {} 门课程", idx + 1),
                18,
                kit::WHITE,
            )),
    );

    let mut info = kit::card().child(kit::text("课程信息", 16, kit::WHITE));
    for spec in COURSE_FIELDS.iter().take(3) {
        info = info.child(field_row(spec, &st));
    }
    root = root.child(info.margin_bottom(12));

    let mut timing = kit::card().child(kit::text("上课时间", 16, kit::WHITE));
    for spec in COURSE_FIELDS.iter().skip(3) {
        timing = timing.child(field_row(spec, &st));
    }
    timing = timing.child(hint_line(&format!(
        "按当前设置：{} · 第 {} 节 {}",
        course.detail_line(d.total_sections()),
        course.start_section,
        d.section_time(course.start_section).unwrap_or_else(|| "—".into())
    )));
    root = root.child(timing.margin_bottom(12));

    if !st.draft_status.is_empty() {
        root = root.child(
            kit::card()
                .margin_bottom(12)
                .child(kit::text("状态", 14, kit::WHITE))
                .child(kit::text(&st.draft_status, 12, kit::MUTED)),
        );
    }

    root = root.child(kit::action_button(
        "完成",
        crate::ui::EVENT_BACK_DRAFT,
        kit::BLUE,
    ));
    root = root.child(
        kit::action_button(
            "删除这门课",
            crate::ui::EVENT_DELETE_CURRENT_COURSE,
            kit::RED,
        )
        .margin_top(12),
    );
    shell(root)
}

/// 进入某个页面（统一走这里，保证草稿状态提示清理干净）
pub fn goto(page: Page) {
    let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
    st.page = page;
    st.draft_status.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::FileType;

    fn test_state() -> AppState {
        AppState {
            root_element_id: None,
            schedule_json: None,
            summary: None,
            file_name: None,
            import_status: String::new(),
            push_status: String::new(),
            export_status: String::new(),
            export_json: None,
            exporting: false,
            export_token: 0,
            export_timer: None,
            export_target: None,
            file_type: FileType::Json,
            devices: Vec::new(),
            selected_addr: None,
            registered_devices: Vec::new(),
            device_timer_started: false,
            page: Page::Draft,
            draft: ScheduleDraft::default(),
            editing_course: Some(0),
            draft_status: String::new(),
        }
    }

    #[test]
    fn payload_value_is_extracted() {
        let payload = r#"{"type":"input","clientX":0,"clientY":0,"value":"高等数学","checked":false}"#;
        assert_eq!(extract_value(payload).as_deref(), Some("高等数学"));
        // 空串也要能取到（用户清空输入框）
        assert_eq!(extract_value(r#"{"type":"change","value":""}"#).as_deref(), Some(""));
        // 没有 value（比如点击事件）→ None
        assert_eq!(extract_value(r#"{"type":"click","clientX":3}"#), None);
        assert_eq!(extract_value(""), None);
        // 裸文本兜底
        assert_eq!(extract_value("19:30").as_deref(), Some("19:30"));
    }

    #[test]
    fn draft_inputs_write_into_draft() {
        let mut st = test_state();
        assert!(apply_input("name", "  2026 秋季 ", &mut st).is_none());
        assert_eq!(st.draft.name, "2026 秋季");
        assert!(apply_input("year", "2026", &mut st).is_none());
        assert_eq!(st.draft.start_year, 2026);
        assert!(apply_input("month", "9", &mut st).is_none());
        assert_eq!(st.draft.start_month, 9);
        assert!(apply_input("day", "13", &mut st).is_none());
        assert_eq!(st.draft.start_day, 13);
        assert!(apply_input("total_weeks", "20", &mut st).is_none());
        assert_eq!(st.draft.total_weeks, 20);
        assert!(apply_input("current_week", "7", &mut st).is_none());
        assert_eq!(st.draft.current_week, 7);
        assert!(apply_input("morning", "4", &mut st).is_none());
        assert_eq!(st.draft.morning, 4);
        assert_eq!(st.draft.start_date_str(), "2026/09/13");
    }

    #[test]
    fn half_typed_numbers_do_not_break_state() {
        let mut st = test_state();
        st.draft.total_weeks = 18;
        // 用户清空或打成非数字时，状态保持不变（避免边打字边被改写）
        assert!(apply_input("total_weeks", "", &mut st).is_none());
        assert_eq!(st.draft.total_weeks, 18);
        assert!(apply_input("total_weeks", "1a", &mut st).is_none());
        assert_eq!(st.draft.total_weeks, 18);
        // 超范围一律夹住
        assert!(apply_input("total_weeks", "99", &mut st).is_none());
        assert_eq!(st.draft.total_weeks, 30);
        assert!(apply_input("month", "0", &mut st).is_none());
        assert_eq!(st.draft.start_month, 1);
    }

    #[test]
    fn february_day_is_clamped() {
        let mut st = test_state();
        apply_input("year", "2027", &mut st);
        apply_input("month", "2", &mut st);
        apply_input("day", "31", &mut st);
        assert_eq!(st.draft.start_day, 28, "2 月不留 31 号");
        apply_input("year", "2028", &mut st);
        apply_input("day", "29", &mut st);
        assert_eq!(st.draft.start_day, 29, "闰年 2 月有 29 天");
    }

    #[test]
    fn course_text_fields() {
        let mut st = test_state();
        st.draft.courses.push(CourseDraft::default());
        assert!(apply_input("c_name", "高等数学", &mut st).is_none());
        assert_eq!(st.draft.courses[0].name, "高等数学");
        assert!(apply_input("c_location", "A101", &mut st).is_none());
        assert!(apply_input("c_teacher", "张老师", &mut st).is_none());
        assert!(st.draft.courses[0].detail_line(14).contains("A101"));
        // 自定义时间：留空 = 按节次；填了就算自定义
        assert!(!st.draft.courses[0].uses_custom_time());
        assert!(apply_input("c_custom_start", "19:30", &mut st).is_none());
        assert!(st.draft.courses[0].uses_custom_time());
        assert!(apply_input("c_custom_end", "20:30", &mut st).is_none());
        assert!(st.draft.courses[0].detail_line(14).contains("19:30–20:30"));
    }

    #[test]
    fn course_numbers_are_clamped_and_ranges_repaired() {
        let mut st = test_state();
        st.draft.total_weeks = 10;
        st.draft.morning = 6;
        st.draft.afternoon = 5;
        st.draft.evening = 3;
        st.draft.courses.push(CourseDraft::new_in(10));

        // 开始节超过每天节数 → 夹到 14
        apply_input("c_start_sec", "99", &mut st);
        assert_eq!(st.draft.courses[0].start_section, 14);
        assert_eq!(st.draft.courses[0].end_section, 14);

        // 结束节小于开始节 → 反过来修正
        apply_input("c_end_sec", "3", &mut st);
        assert_eq!(st.draft.courses[0].start_section, 3);
        assert_eq!(st.draft.courses[0].end_section, 3);

        apply_input("c_end_week", "4", &mut st);
        assert_eq!(st.draft.courses[0].end_week, 4);
        // 起始周填到结束周之后：把结束周一起推后，保证区间合法
        apply_input("c_start_week", "8", &mut st);
        assert_eq!(st.draft.courses[0].start_week, 8);
        assert_eq!(st.draft.courses[0].end_week, 8);

        // 总周数改小 → 课程周次跟着收
        apply_input("total_weeks", "5", &mut st);
        assert!(st.draft.courses[0].end_week <= 5);
        assert!(st.draft.current_week <= 5);
    }

    #[test]
    fn weekday_and_week_type_parsing() {
        let mut st = test_state();
        st.draft.courses.push(CourseDraft::default());
        for (raw, want) in [
            ("3", 3u32),
            ("周三", 3),
            ("星期三", 3),
            (" 7 ", 7),
            ("日", 7),
            ("周日", 7),
            ("1", 1),
        ] {
            apply_input("c_day", raw, &mut st);
            assert_eq!(st.draft.courses[0].day_of_week, want, "输入 {raw}");
        }
        // 打不出来的先不改
        apply_input("c_day", "8", &mut st);
        assert_eq!(st.draft.courses[0].day_of_week, 1);
        apply_input("c_day", "周八", &mut st);
        assert_eq!(st.draft.courses[0].day_of_week, 1);

        for (raw, want) in [("0", 0u32), ("每周", 0), ("单周", 1), ("单", 1), ("双", 2)] {
            apply_input("c_week_type", raw, &mut st);
            assert_eq!(st.draft.courses[0].week_type, want, "输入 {raw}");
        }
    }

    #[test]
    fn unknown_field_reports_error() {
        let mut st = test_state();
        st.draft.courses.push(CourseDraft::default());
        assert!(apply_input("c_nonsense", "x", &mut st).is_some());
        assert!(apply_input("nonsense", "x", &mut st).is_some());
    }

    #[test]
    fn course_field_without_selection_reports_error() {
        let mut st = test_state();
        st.editing_course = None;
        assert!(apply_input("c_name", "x", &mut st).is_some());
    }

    #[test]
    fn field_text_round_trips() {
        let mut st = test_state();
        st.draft.courses.push(CourseDraft::default());
        for f in DRAFT_FIELDS.iter().map(|s| s.key) {
            assert!(!field_text(f, &st).is_empty(), "{f} 应有初始值");
        }
        for f in COURSE_FIELDS.iter().map(|s| s.key) {
            let _ = field_text(f, &st); // 不 panic 即可
        }
        apply_input("c_name", "线性代数", &mut st);
        assert_eq!(field_text("c_name", &st), "线性代数");
    }

    #[test]
    fn draft_builds_after_typing() {
        let mut st = test_state();
        apply_input("name", "手打课表", &mut st);
        st.draft.courses.push(CourseDraft::default());
        apply_input("c_name", "高等数学", &mut st);
        apply_input("c_day", "周二", &mut st);
        let json = st.draft.build_json().unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["schedule_name"], "手打课表");
        assert_eq!(v["courses"][0]["name"], "高等数学");
        assert_eq!(v["courses"][0]["dayOfWeek"], 2);
    }
}
