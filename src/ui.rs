//! 插件页面 UI（psys-world-v4 的 ui Builder API）
//! 布局参照 Loop 课表导入器：圆角行卡片 + 可点击行选择，全部文字左对齐。
//! 首页不使用原生 Select（宿主渲染样式不可控），设备与格式都用自绘行选择；
//! 「新建课表」页（ui_editor.rs）则全部用原生 INPUT，按非受控方式渲染。

use crate::state::{FileType, Page};
use crate::{creator, ics, push, schedule, state, ui_editor};
use astrobox_ng_wit::astrobox::psys_host_v4::{self, ui};

pub const EVENT_IMPORT: &str = "nexio_import_json";
pub const EVENT_PUSH: &str = "nexio_push_band";
pub const EVENT_EXPORT: &str = "nexio_export_from_band";
pub const EVENT_SAVE_EXPORT: &str = "nexio_save_export_json";
pub const EVENT_REFRESH_DEVICES: &str = "nexio_refresh_devices";
pub const EVENT_FMT_JSON: &str = "nexio_fmt_json";
pub const EVENT_FMT_ICS: &str = "nexio_fmt_ics";
pub const EVENT_DEVICE_PICK_PREFIX: &str = "nexio_device_pick_";

// ── 「新建课表」相关事件 ──
pub const EVENT_NEW_SCHEDULE: &str = "nexio_new_schedule";
pub const EVENT_BACK_HOME: &str = "nexio_back_home";
pub const EVENT_BACK_DRAFT: &str = "nexio_back_draft";
pub const EVENT_ADD_COURSE: &str = "nexio_add_course";
pub const EVENT_BUILD_SCHEDULE: &str = "nexio_build_schedule";
pub const EVENT_SAVE_SCHEDULE_JSON: &str = "nexio_save_schedule_json";
pub const EVENT_OPEN_COURSE_PREFIX: &str = "nexio_open_course_";
pub const EVENT_DELETE_COURSE_PREFIX: &str = "nexio_delete_course_";
pub const EVENT_DELETE_CURRENT_COURSE: &str = "nexio_delete_current_course";

pub(crate) const BG: &str = "#191919";
pub(crate) const CARD: &str = "#262626";
pub(crate) const CARD_HI: &str = "#333333";
pub(crate) const BLUE: &str = "#0090FF";
/// 「从手环获取」按钮：读设备方向，用深蓝与「推送」的主蓝区分开
const DEEP_BLUE: &str = "#1B4B75";
pub(crate) const RED: &str = "#C14848";
pub(crate) const WHITE: &str = "#FFFFFF";
pub(crate) const MUTED: &str = "#9A9A9A";

/// 统一的 UI 事件入口（Click / 输入框打字）
pub async fn handle_ui_event(event_id: &str, event: ui::Event, event_payload: &str) {
    // 输入框打字：只把值写进草稿，**不重绘**
    // （重绘会把 React 的受控值刷回去，光标也会跳，表现就是「点了也打不进字」）
    if matches!(event, ui::Event::Input | ui::Event::Change) {
        if let Some(field) = event_id.strip_prefix(ui_editor::INPUT_PREFIX) {
            // 哪怕载荷取不到值也不重绘：至少不会打断输入
            if let Some(value) = ui_editor::extract_value(event_payload) {
                let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
                let err = ui_editor::apply_input(field, &value, &mut st);
                match err {
                    Some(e) => st.draft_status = e,
                    None => st.draft_status.clear(),
                }
            }
        }
        return;
    }
    if !matches!(event, ui::Event::Click) {
        return;
    }
    if let Some(idx) = event_id.strip_prefix(EVENT_DEVICE_PICK_PREFIX) {
        if let Ok(i) = idx.parse::<usize>() {
            pick_device(i).await;
        }
        return;
    }
    // 课程列表：打开 / 删除
    if let Some(idx) = event_id.strip_prefix(EVENT_OPEN_COURSE_PREFIX) {
        if let Ok(i) = idx.parse::<usize>() {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            if st.page == Page::Draft && i < st.draft.courses.len() {
                st.editing_course = Some(i);
                st.page = Page::Course;
                st.draft_status.clear();
            }
        }
        rerender();
        return;
    }
    if let Some(idx) = event_id.strip_prefix(EVENT_DELETE_COURSE_PREFIX) {
        if let Ok(i) = idx.parse::<usize>() {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            if st.page == Page::Draft && i < st.draft.courses.len() {
                let removed = st.draft.courses.remove(i);
                st.draft_status = format!(
                    "已删除「{}」",
                    if removed.name.is_empty() {
                        "未命名课程".to_string()
                    } else {
                        removed.name
                    }
                );
            }
        }
        rerender();
        return;
    }
    match event_id {
        EVENT_IMPORT => import_flow().await,
        EVENT_PUSH => push_flow().await,
        EVENT_EXPORT => export_flow().await,
        EVENT_SAVE_EXPORT => save_export_flow().await,
        EVENT_REFRESH_DEVICES => {
            set_push_status("");
            refresh_devices().await;
            push::register_recv_on_connected_devices().await;
        }
        EVENT_FMT_JSON => {
            state::state().lock().unwrap_or_else(|p| p.into_inner()).file_type = FileType::Json;
            rerender();
        }
        EVENT_FMT_ICS => {
            state::state().lock().unwrap_or_else(|p| p.into_inner()).file_type = FileType::Ics;
            rerender();
        }
        EVENT_NEW_SCHEDULE => {
            ui_editor::goto(Page::Draft);
            rerender();
        }
        EVENT_BACK_HOME => {
            ui_editor::goto(Page::Home);
            rerender();
        }
        EVENT_BACK_DRAFT => {
            ui_editor::goto(Page::Draft);
            rerender();
        }
        EVENT_ADD_COURSE => add_course(),
        EVENT_DELETE_CURRENT_COURSE => delete_current_course(),
        EVENT_BUILD_SCHEDULE => build_schedule(),
        EVENT_SAVE_SCHEDULE_JSON => save_schedule_flow().await,
        _ => {}
    }
}

fn add_course() {
    let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
    let total_weeks = st.draft.total_weeks.max(1);
    st.draft.courses.push(creator::CourseDraft::new_in(total_weeks));
    let idx = st.draft.courses.len() - 1;
    st.editing_course = Some(idx);
    st.page = Page::Course;
    st.draft_status.clear();
    drop(st);
    rerender();
}

fn delete_current_course() {
    let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(i) = st.editing_course {
        if i < st.draft.courses.len() {
            st.draft.courses.remove(i);
        }
    }
    st.editing_course = None;
    st.page = Page::Draft;
    st.draft_status = "已删除该课程".into();
    drop(st);
    rerender();
}

/// 把草稿生成 v4 整表并载入当前课表（与导入文件同一套归一化）
fn build_schedule() {
    let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
    match st.draft.build_json() {
        Ok(text) => match schedule::import_str(&text) {
            Ok(imported) => {
                st.schedule_json = Some(imported.json);
                st.summary = Some(imported.summary);
                st.file_name = Some("插件内创建".into());
                st.import_status = "已载入手建课表 ✓".into();
                st.export_json = None;
                st.export_status.clear();
                st.draft_status.clear();
                st.page = Page::Home;
            }
            Err(e) => st.draft_status = format!("生成的课表未通过校验：{e}"),
        },
        Err(e) => st.draft_status = e,
    }
    drop(st);
    rerender();
}

async fn pick_device(i: usize) {
    {
        let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        if let Some((addr, _)) = st.devices.get(i).cloned() {
            st.selected_addr = Some(addr);
        }
    }
    rerender();
}

/// 从手环提取课表：向选中设备发 action=export，回包在 push::handle_export_response 里接
async fn export_flow() {
    let selected = {
        let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        st.selected_addr.clone().and_then(|addr| {
            st.devices
                .iter()
                .find(|(a, _)| a == &addr)
                .map(|(_, name)| (addr, name.clone()))
        })
    };
    let Some((addr, name)) = selected else {
        set_export_status("未选择设备：请先连接手环，并在「目标设备」中选择");
        rerender();
        return;
    };

    // 已经有一轮在等回包：不重复发（手环端没有去重，重复发会让回包来源变乱）
    {
        let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        if st.exporting {
            drop(st);
            rerender();
            return;
        }
    }

    let token = schedule::now_ms();
    {
        let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        st.exporting = true;
        st.export_token = token;
        st.export_target = Some(name.clone());
        st.export_status = format!("正在向「{name}」请求课表…（请保持手表上的课程表应用打开）");
    }
    rerender();

    match push::request_export(&addr, &name).await {
        Ok(()) => {
            // 超时兜底：手环没开着应用时消息会石沉大海，不能让界面一直转
            let payload = format!("{}{token}", push::EXPORT_TIMEOUT_PREFIX);
            let timer = psys_host_v4::timer::set_timeout(push::EXPORT_TIMEOUT_MS, &payload);
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            // 回包可能比定时器登记还快（极快的情况下 exporting 已结束），此时直接取消
            if st.exporting && st.export_token == token {
                st.export_timer = Some(timer);
            } else {
                psys_host_v4::timer::clear_timer(timer);
            }
        }
        Err(e) => {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            st.exporting = false;
            st.export_status = e;
        }
    }
    // 手环端要先把消息收进来才会回，注册接收后再刷一次
    push::register_recv_on_connected_devices().await;
    rerender();
}

/// 把从手环提取到的 JSON 保存成本地文件（分块写入：start → write → finish）
async fn save_export_flow() {
    let json = state::state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .export_json
        .clone();
    let Some(json) = json else {
        set_export_status("还没有从手环获取到课表");
        rerender();
        return;
    };

    match save_json_file(&json, "手环课表.json").await {
        SaveOutcome::Saved(name) => set_export_status(format!("已保存到 {name} ✓")),
        SaveOutcome::Cancelled => set_export_status("已取消保存"),
        SaveOutcome::Failed => set_export_status("保存失败：写入文件时出错"),
    }
    rerender();
}

/// 把当前课表（导入的或手建的）另存为 JSON 文件
async fn save_schedule_flow() {
    let (json, file_name, title) = {
        let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        (
            st.schedule_json.clone(),
            st.file_name.clone(),
            st.summary.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
        )
    };
    let Some(json) = json else {
        set_import_status("还没有课表：先导入文件或新建一份");
        rerender();
        return;
    };
    // 导入的文件沿用原名；手建的课表用课表名（导出时手环里认的是这个名字）
    let default_name = match file_name {
        Some(n) if n.to_ascii_lowercase().ends_with(".json") => n,
        _ => {
            let t = title.trim();
            if t.is_empty() {
                "课表.json".to_string()
            } else {
                format!("{}.json", sanitize_file_name(t))
            }
        }
    };

    set_import_status("正在保存 JSON 文件…");
    rerender();

    match save_json_file(&json, &default_name).await {
        SaveOutcome::Saved(path) => set_import_status(format!("已保存到 {path} ✓")),
        SaveOutcome::Cancelled => set_import_status("已取消保存"),
        SaveOutcome::Failed => set_import_status("保存失败：写入文件时出错"),
    }
    rerender();
}

/// 课表名 → 能当文件名的形式（去掉 Windows 不允许的字符）
fn sanitize_file_name(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

enum SaveOutcome {
    Saved(String),
    Cancelled,
    Failed,
}

/// 通用「另存为 JSON」：save_file_start → write_chunk → finish
async fn save_json_file(json: &str, default_name: &str) -> SaveOutcome {
    let filter = psys_host_v4::dialog::FilterConfig {
        multiple: false,
        extensions: vec!["json".to_string()],
        default_directory: String::new(),
        default_file_name: default_name.to_string(),
    };
    let session = match psys_host_v4::dialog::save_file_start(filter).await {
        Ok(s) => s,
        Err(_) => return SaveOutcome::Cancelled,
    };
    let name = session.name.clone();
    let written = psys_host_v4::dialog::save_file_write_chunk(
        session.session_id,
        json.as_bytes().to_vec(),
    )
    .await
    .map_err(|_| ());
    let finished = match written {
        Ok(()) => psys_host_v4::dialog::save_file_finish(session.session_id)
            .await
            .map_err(|_| ()),
        Err(()) => {
            psys_host_v4::dialog::save_file_abort(session.session_id).await;
            Err(())
        }
    };
    match finished {
        Ok(()) => SaveOutcome::Saved(name),
        Err(_) => SaveOutcome::Failed,
    }
}

async fn import_flow() {
    set_import_status("正在打开文件选择器…");
    rerender();

    let extensions: Vec<String> = {
        let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        match st.file_type {
            FileType::Json => vec!["json"],
            FileType::Ics => vec!["ics", "ical", "icalendar"],
        }
        .into_iter()
        .map(str::to_string)
        .collect()
    };

    let picked = psys_host_v4::dialog::pick_file(
        psys_host_v4::dialog::PickConfig {
            read: true,
            copy_to: None,
        },
        psys_host_v4::dialog::FilterConfig {
            multiple: false,
            extensions,
            default_directory: String::new(),
            default_file_name: String::new(),
        },
    )
    .await;

    let pick = match picked {
        Ok(p) => p,
        Err(e) => {
            set_import_status(format!("未选择文件：{e}"));
            rerender();
            return;
        }
    };
    if pick.data.is_empty() {
        set_import_status("未选择文件或文件为空");
        rerender();
        return;
    }
    set_import_status(format!("正在解析 {}…", pick.name));
    rerender();

    let lower = pick.name.to_ascii_lowercase();
    let looks_ics =
        lower.ends_with(".ics") || lower.ends_with(".ical") || lower.ends_with(".icalendar");
    let result = if looks_ics {
        // ICS：先转成 v4 整表，再走统一的归一化流程
        match std::str::from_utf8(&pick.data)
            .map_err(|_| "ICS 文件不是 UTF-8 文本".to_string())
            .and_then(|text| ics::ics_to_payload(text.trim_start_matches('\u{feff}'), &pick.name))
        {
            Ok(payload) => schedule::import_str(&payload.to_string()),
            Err(e) => Err(e),
        }
    } else {
        schedule::import_json(&pick.data)
    };

    match result {
        Ok(imported) => {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            st.schedule_json = Some(imported.json);
            st.summary = Some(imported.summary);
            st.file_name = Some(pick.name);
            st.import_status = "导入成功 ✓".into();
            // 导入的新文件取代手环快照：旧的「保存 JSON」按钮不该再指向过期数据
            st.export_json = None;
            st.export_status.clear();
        }
        Err(e) => {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            st.schedule_json = None;
            st.summary = None;
            st.file_name = None;
            st.import_status = format!("导入失败：{e}");
        }
    }
    tracing::info!("课表文件处理完成");
    rerender();
}

async fn push_flow() {
    let selected = {
        let st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        st.selected_addr.clone().and_then(|addr| {
            st.devices
                .iter()
                .find(|(a, _)| a == &addr)
                .map(|(_, name)| (addr, name.clone()))
        })
    };
    let json = state::state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .schedule_json
        .clone();
    let Some(json) = json else {
        set_push_status("请先导入课表文件");
        rerender();
        return;
    };
    let Some((addr, name)) = selected else {
        set_push_status("未选择设备：请先连接手环并在「目标设备」中选择");
        rerender();
        return;
    };

    set_push_status(format!("正在推送到「{name}」…"));
    rerender();

    let msg = push::push_to_device(&addr, &name, &json).await;
    set_push_status(msg);
    push::register_recv_on_connected_devices().await;
    rerender();
}

/// 查询已连接设备，更新设备列表；若原选择已失效则自动选第一台
pub async fn refresh_devices() {
    let devices = push::connected_devices().await;
    let page = {
        let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        st.devices = devices
            .iter()
            .map(|d| (d.addr.clone(), d.name.clone()))
            .collect();
        let still_selected = st
            .selected_addr
            .as_ref()
            .map(|a| st.devices.iter().any(|(addr, _)| addr == a))
            .unwrap_or(false);
        if !still_selected {
            st.selected_addr = st.devices.first().map(|(a, _)| a.clone());
        }
        st.page
    };
    // 只在首页重绘：别的页面正在打字时重绘会把输入框重建、光标跳走
    if page == Page::Home {
        rerender();
    }
}

fn set_import_status(s: impl Into<String>) {
    state::state().lock().unwrap_or_else(|p| p.into_inner()).import_status = s.into();
}

fn set_push_status(s: impl Into<String>) {
    state::state().lock().unwrap_or_else(|p| p.into_inner()).push_status = s.into();
}

fn set_export_status(s: impl Into<String>) {
    state::state().lock().unwrap_or_else(|p| p.into_inner()).export_status = s.into();
}

pub(crate) fn text(content: &str, size: u32, color: &str) -> ui::Element {
    ui::Element::new(ui::ElementType::P, Some(content))
        .size(size)
        .text_color(color)
}

/// 圆角行卡片（略亮于背景，内容纵向排列，内部间距用 gap）
pub(crate) fn card() -> ui::Element {
    ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full()
        .bg(CARD)
        .radius(18)
        .padding(16)
        .gap(6)
}

/// 原生 Button（点击保证可用）；text-align 尝试左对齐，宿主不支持则居中
pub(crate) fn action_button(label: &str, event_id: &str, bg: &str) -> ui::Element {
    ui::Element::new(ui::ElementType::Button, Some(label))
        .on(ui::Event::Click, event_id)
        .width_full()
        .height(50)
        .bg(bg)
        .radius(18)
        .padding_left(20)
        .size(15)
        .text_color(WHITE)
        .prop("text-align", "left")
}

pub fn build_main_ui() -> ui::Element {
    let page = state::state().lock().unwrap_or_else(|p| p.into_inner()).page;
    match page {
        Page::Draft => return ui_editor::build_draft_page(),
        Page::Course => return ui_editor::build_course_page(),
        Page::Home => {}
    }
    let st = state::state().lock().unwrap_or_else(|p| p.into_inner());

    let mut root = ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full()
        .height_full()
        .bg(BG)
        .padding(16);

    // ── 目标设备卡：可点击设备行 + 右上角刷新（绝对定位，不依赖 flex_grow）──
    let device_subtitle = if st.devices.is_empty() {
        "未发现设备，请先在 AstroBox 中连接手环"
    } else {
        "点击选择课表要推送到的设备"
    };
    let mut device_card = card()
        .relative()
        .child(text("目标设备", 16, WHITE))
        .child(text(device_subtitle, 12, MUTED))
        .child(
            ui::Element::new(ui::ElementType::Button, Some("刷新设备"))
                .on(ui::Event::Click, EVENT_REFRESH_DEVICES)
                .absolute()
                .top(14)
                .right(14)
                .z_index(1)
                .width(96)
                .height(32)
                .bg(BLUE)
                .radius(16)
                .size(13)
                .text_color(WHITE),
        );

    if st.devices.is_empty() {
        device_card = device_card.child(
            ui::Element::new(ui::ElementType::Div, None)
                .width_full()
                .bg(BG)
                .radius(12)
                .padding(12)
                .margin_top(4)
                .child(text("未连接设备", 14, RED)),
        );
    } else {
        for (i, (_, name)) in st.devices.iter().enumerate() {
            let is_selected = st
                .selected_addr
                .as_ref()
                .map(|a| st.devices.iter().position(|(addr, _)| addr == a) == Some(i))
                .unwrap_or(false);
            let (row_bg, name_color, mark) = if is_selected {
                (CARD_HI, WHITE, " ✓")
            } else {
                (BG, MUTED, "")
            };
            device_card = device_card.child(
                ui::Element::new(ui::ElementType::Div, None)
                    .flex()
                    .flex_direction(ui::FlexDirection::Row)
                    .align_center()
                    .width_full()
                    .bg(row_bg)
                    .radius(12)
                    .padding(12)
                    .margin_top(4)
                    .on(ui::Event::Click, &format!("{EVENT_DEVICE_PICK_PREFIX}{i}"))
                    .child(text(&format!("{name}{mark}"), 14, name_color)),
            );
        }
    }
    root = root.child(device_card.margin_bottom(12));

    // ── 课表文件卡：格式切换（自绘分段按钮）+ 导入状态 ──
    let fmt_pill = |label: &str, active: bool, event_id: &str| {
        let (bg, fg) = if active { (BLUE, WHITE) } else { (BG, MUTED) };
        ui::Element::new(ui::ElementType::Button, Some(label))
            .on(ui::Event::Click, event_id)
            .width_full()
            .height(36)
            .bg(bg)
            .radius(10)
            .size(13)
            .text_color(fg)
    };
    let mut file_card = card()
        .child(text("课表文件", 16, WHITE))
        .child(
            ui::Element::new(ui::ElementType::Div, None)
                .flex()
                .flex_direction(ui::FlexDirection::Row)
                .align_center()
                .width_full()
                .margin_top(4)
                .child(
                    // 各占一半、内侧留 4px 内边距 → 按钮间 8px 空隙，总宽不溢出
                    ui::Element::new(ui::ElementType::Div, None)
                        .flex()
                        .flex_direction(ui::FlexDirection::Row)
                        .width_half()
                        .padding_right(4)
                        .child(fmt_pill(
                            "课表 JSON",
                            st.file_type == FileType::Json,
                            EVENT_FMT_JSON,
                        )),
                )
                .child(
                    ui::Element::new(ui::ElementType::Div, None)
                        .flex()
                        .flex_direction(ui::FlexDirection::Row)
                        .width_half()
                        .padding_left(4)
                        .child(fmt_pill(
                            "课表 ICS",
                            st.file_type == FileType::Ics,
                            EVENT_FMT_ICS,
                        )),
                ),
        )
        .child(text(&st.import_status, 12, MUTED));
    if let Some(summary) = &st.summary {
        for line in summary.detail_lines() {
            file_card = file_card.child(text(&line, 12, MUTED));
        }
    }
    root = root.child(file_card.margin_bottom(12));

    // ── 手动创建卡：不依赖外部文件，直接在插件里搭一份课表 ──
    let mut manual_card = card()
        .child(text("手动创建课表", 16, WHITE))
        .child(text(
            "不用准备 JSON：用滑动选择器逐项设置学期、课程，生成后可直接推送",
            12,
            MUTED,
        ))
        .child(text(
            &format!(
                "草稿：{} · {} 门课 · {} 起 {} 周",
                st.draft.name,
                st.draft.courses.len(),
                st.draft.start_date_str(),
                st.draft.total_weeks
            ),
            12,
            MUTED,
        ));
    if !st.draft.courses.is_empty() {
        manual_card = manual_card.child(text(
            "点下面的按钮继续编辑（已有草稿不会被清空）",
            12,
            MUTED,
        ));
    }
    manual_card = manual_card.child(
        ui::Element::new(ui::ElementType::Button, Some(if st.draft.courses.is_empty() {
            "新建课表"
        } else {
            "继续编辑课表"
        }))
        .on(ui::Event::Click, EVENT_NEW_SCHEDULE)
        .width_full()
        .height(44)
        .bg(CARD_HI)
        .radius(16)
        .size(14)
        .text_color(WHITE)
        .margin_top(6),
    );
    root = root.child(manual_card.margin_bottom(12));

    // ── 操作按钮：导入文件 / 从手环获取 / 推送到手环（+ 提取后可保存快照）──
    let export_label = if st.exporting {
        "正在等手环回传…"
    } else {
        "从手环获取课表"
    };
    root = root
        .child(action_button("选择文件", EVENT_IMPORT, CARD).margin_bottom(12))
        .child(action_button(export_label, EVENT_EXPORT, DEEP_BLUE).margin_bottom(12))
        .child(action_button("推送到手环", EVENT_PUSH, BLUE));
    if st.schedule_json.is_some() {
        root = root.child(
            action_button("保存课表 JSON 文件", EVENT_SAVE_SCHEDULE_JSON, CARD).margin_top(12),
        );
    }
    if st.export_json.is_some() {
        root = root.child(action_button("保存 JSON 文件", EVENT_SAVE_EXPORT, CARD).margin_top(12));
    }

    // ── 状态卡（有结果才显示）：提取与推送各占一行 ──
    if !st.export_status.is_empty() || !st.push_status.is_empty() {
        let mut status_card = card().margin_top(12).child(text("状态", 16, WHITE));
        if !st.export_status.is_empty() {
            status_card = status_card.child(text(&st.export_status, 12, MUTED));
        }
        if !st.push_status.is_empty() {
            status_card = status_card.child(text(&st.push_status, 12, MUTED));
        }
        root = root.child(status_card);
    }

    root = root
        .child(text("", 8, WHITE).margin_top(12))
        .child(text("支持 Nexio 课程表 v4 整表 JSON，或 WakeUp 等应用导出的课表 ICS。", 12, MUTED))
        .child(text("推送后请打开手环上的课程表应用查看；应用打开时也会自动向本插件拉取。", 12, MUTED))
        .child(text(
            "「从手环获取课表」读取手环本地缓存，需要手表上先打开课程表应用。",
            12,
            MUTED,
        ));

    root
}

pub fn render_main_ui(element_id: &str) {
    {
        let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
        st.root_element_id = Some(element_id.to_string());
    }
    // 打开页面时刷新设备列表，并为已连接设备补注册接收；
    // 另挂一个 15s 定时器周期刷新（手环晚于页面连接也能出现在列表里）
    astrobox_ng_wit::spawn(async {
        refresh_devices().await;
        push::register_recv_on_connected_devices().await;
        let first = {
            let mut st = state::state().lock().unwrap_or_else(|p| p.into_inner());
            let first = !st.device_timer_started;
            st.device_timer_started = true;
            first
        };
        if first {
            psys_host_v4::timer::set_interval(15000, "device_refresh");
        }
    });
    psys_host_v4::ui::render(element_id, build_main_ui());
}

pub fn rerender() {
    let root = state::state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .root_element_id
        .clone();
    if let Some(id) = root {
        psys_host_v4::ui::render(&id, build_main_ui());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_is_sanitized() {
        assert_eq!(sanitize_file_name("2026 秋季学期"), "2026 秋季学期");
        assert_eq!(sanitize_file_name("课表:第一节?"), "课表_第一节_");
        assert_eq!(sanitize_file_name("a/b\\c|d*e\"f<g>h"), "a_b_c_d_e_f_g_h");
        assert_eq!(sanitize_file_name("  "), "");
    }

    #[test]
    fn save_default_name_prefers_schedule_title_for_handmade() {
        // 手建课表：file_name 是「插件内创建」→ 用课表名做文件名
        let title = "手建课表";
        let file_name: Option<String> = Some("插件内创建".into());
        let name = match file_name {
            Some(n) if n.to_ascii_lowercase().ends_with(".json") => n,
            _ => format!("{}.json", sanitize_file_name(title)),
        };
        assert_eq!(name, "手建课表.json");
        // 导入的 JSON：沿用原文件名
        let imported: Option<String> = Some("my-schedule.json".into());
        let name = match imported {
            Some(n) if n.to_ascii_lowercase().ends_with(".json") => n,
            _ => "课表.json".to_string(),
        };
        assert_eq!(name, "my-schedule.json");
    }
}
