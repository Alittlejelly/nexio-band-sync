use crate::creator::ScheduleDraft;
use std::sync::{Mutex, OnceLock};

/// 插件页面：首页（导入/推送）↔ 课表草稿（基本信息 + 课程列表）↔ 单门课程编辑
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Draft,
    Course,
}

/// 导入课表的摘要信息（用于 UI 展示）
#[derive(Debug)]
pub struct Summary {
    pub name: String,
    pub courses: usize,
    pub class_start_time: String,
    pub total_weeks: String,
    pub current_week: String,
    pub holidays: usize,
    /// v4.1 逐日裁决覆盖（overrides）的有效条目数
    pub overrides: usize,
    pub warnings: Vec<String>,
}

impl Summary {
    pub fn detail_lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("课表名称：{}", self.name),
            format!("课程数量：{} 门", self.courses),
            format!(
                "学期开始：{}",
                if self.class_start_time.is_empty() {
                    "未填写"
                } else {
                    &self.class_start_time
                }
            ),
            format!("总周数：{}　当前周：{}", self.total_weeks, self.current_week),
            format!("假期 / 调休：{} 条", self.holidays),
        ];
        if self.overrides > 0 {
            lines.push(format!("逐日覆盖：{} 天（v4.1）", self.overrides));
        }
        for w in &self.warnings {
            lines.push(format!("⚠ {w}"));
        }
        lines
    }
}

/// 要导入的课表文件格式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Json,
    Ics,
}

pub struct AppState {
    pub root_element_id: Option<String>,
    /// 归一化后可直接推送给手环的 v4 整表 JSON
    pub schedule_json: Option<String>,
    pub summary: Option<Summary>,
    /// 导入的文件名（有则展示在信息卡第一行）
    pub file_name: Option<String>,
    pub import_status: String,
    pub push_status: String,
    /// 「从手环获取课表」的状态文案
    pub export_status: String,
    /// 从手环提取到的课表 JSON（用于「保存 JSON 文件」；导入新文件时清空）
    pub export_json: Option<String>,
    /// 是否正在等手环回传
    pub exporting: bool,
    /// 本次导出请求的令牌：回包与超时用它判断是否仍是同一轮请求
    pub export_token: u64,
    /// 导出超时定时器 id（收到回包后取消）
    pub export_timer: Option<u64>,
    /// 导出请求发给了哪台设备（文案展示用）
    pub export_target: Option<String>,
    /// 当前选择的文件格式
    pub file_type: FileType,
    /// 已连接设备缓存 (addr, name)
    pub devices: Vec<(String, String)>,
    /// 用户选择的推送目标设备地址
    pub selected_addr: Option<String>,
    /// 已成功注册 interconnect 接收的设备地址
    pub registered_devices: Vec<String>,
    /// 是否已启动设备列表定时刷新（避免重复挂定时器）
    pub device_timer_started: bool,
    /// 当前页面
    pub page: Page,
    /// 手动创建课表的草稿（与导入的课表相互独立）
    pub draft: ScheduleDraft,
    /// 正在编辑的课程下标（Page::Course 时有效）
    pub editing_course: Option<usize>,
    /// 草稿页 / 课程页的状态提示（生成失败、时间格式不对等）
    pub draft_status: String,
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

pub fn state() -> &'static Mutex<AppState> {
    STATE.get_or_init(|| {
        Mutex::new(AppState {
            root_element_id: None,
            schedule_json: None,
            summary: None,
            file_name: None,
            import_status: "尚未导入课表".into(),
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
            page: Page::Home,
            draft: ScheduleDraft::default(),
            editing_course: None,
            draft_status: String::new(),
        })
    })
}
