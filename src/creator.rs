//! 在插件内「从零创建」课表：草稿模型 + v4 整表 JSON 生成
//!
//! 与 `schedule.rs` 的分工：
//! - 这里只管**用户输入** → 一份 v4 整表 JSON（不含 sentAt），通过滑动选择器逐项设置；
//! - 生成出来的 JSON 一律再走 `schedule::import_str` 归一化，因此刚建好的课表
//!   和导入文件得到的课表在后续流程里完全同构（摘要、推送、保存都一样）。
//!
//! 节次时间表按「上午 08:00 / 下午 14:00 / 晚上 19:30」起，每节 40 分钟 + 10 分钟课间
//! 自动生成；课程若勾了自定义时间则用用户填的 HH:MM 覆盖。

use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

/// 一周七天（下标 0 对应 dayOfWeek = 1）
pub const WEEKDAY_NAMES: [&str; 7] =
    ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

/// weekType：0 每周 / 1 单周 / 2 双周
pub const WEEK_TYPE_NAMES: [&str; 3] = ["每周", "单周", "双周"];

/// 上午 / 下午 / 晚上 第一节课的开始时刻（当天分钟数）
const PERIOD_STARTS: [u32; 3] = [8 * 60, 14 * 60, 19 * 60];
/// 单节课时长与课间（分钟）
const LESSON_MINUTES: u32 = 40;
const BREAK_MINUTES: u32 = 10;

/// 一门课的草稿（字段名与 v4 课程字段一一对应）
#[derive(Debug, Clone)]
pub struct CourseDraft {
    pub name: String,
    pub location: String,
    pub teacher: String,
    /// 1=周一 … 7=周日
    pub day_of_week: u32,
    /// 全局节次号（上午 1..6 → 下午接着 7..11 → 晚上 12..14）
    pub start_section: u32,
    pub end_section: u32,
    pub start_week: u32,
    pub end_week: u32,
    /// 0 每周 / 1 单周 / 2 双周
    pub week_type: u32,
    /// "HH:MM"：两个都留空表示按节次时间；填了任意一个就算自定义时间
    pub custom_start: String,
    pub custom_end: String,
}

impl Default for CourseDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            location: String::new(),
            teacher: String::new(),
            day_of_week: 1,
            start_section: 1,
            end_section: 2,
            start_week: 1,
            end_week: 18,
            week_type: 0,
            custom_start: String::new(),
            custom_end: String::new(),
        }
    }
}

impl CourseDraft {
    /// 新建课程时的默认周次跟随整表总周数
    pub fn new_in(total_weeks: u32) -> Self {
        Self {
            end_week: total_weeks.max(1),
            ..Self::default()
        }
    }

    /// 是否使用自定义时间：两个输入框填了任意一个就算（都空 = 按节次）
    pub fn uses_custom_time(&self) -> bool {
        !self.custom_start.trim().is_empty() || !self.custom_end.trim().is_empty()
    }

    pub fn weekday_name(&self) -> &'static str {
        WEEKDAY_NAMES
            .get(self.day_of_week.saturating_sub(1) as usize)
            .copied()
            .unwrap_or("周一")
    }

    pub fn week_type_name(&self) -> &'static str {
        WEEK_TYPE_NAMES
            .get(self.week_type as usize)
            .copied()
            .unwrap_or("每周")
    }

    /// 课程卡上第二行的信息（设计稿里「课程的其他信息，如节数等」）
    pub fn detail_line(&self, total_sections: u32) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.push(self.weekday_name().to_string());
        parts.push(section_label(self.start_section, self.end_section, total_sections));
        parts.push(format!(
            "{}–{}周·{}",
            self.start_week,
            self.end_week,
            self.week_type_name()
        ));
        if self.uses_custom_time() {
            parts.push(format!(
                "{}–{}",
                normalize_hhmm(&self.custom_start),
                normalize_hhmm(&self.custom_end)
            ));
        }
        if !self.location.is_empty() {
            parts.push(self.location.clone());
        }
        if !self.teacher.is_empty() {
            parts.push(self.teacher.clone());
        }
        parts.join(" · ")
    }
}

/// 「第1-2节」这样的节次文案；单节时不带区间
pub fn section_label(start: u32, end: u32, _total: u32) -> String {
    if end > start {
        format!("第{start}-{end}节")
    } else {
        format!("第{start}节")
    }
}

/// 整份课表的草稿
#[derive(Debug, Clone)]
pub struct ScheduleDraft {
    pub name: String,
    pub start_year: i32,
    pub start_month: u32,
    pub start_day: u32,
    pub total_weeks: u32,
    pub current_week: u32,
    pub morning: u32,
    pub afternoon: u32,
    pub evening: u32,
    pub courses: Vec<CourseDraft>,
}

impl Default for ScheduleDraft {
    fn default() -> Self {
        let (y, m, d) = today_ymd();
        Self {
            name: "我的课表".into(),
            start_year: y,
            start_month: m,
            start_day: d,
            total_weeks: 18,
            current_week: 1,
            morning: 6,
            afternoon: 5,
            evening: 3,
            courses: Vec::new(),
        }
    }
}

impl ScheduleDraft {
    pub fn total_sections(&self) -> u32 {
        self.morning + self.afternoon + self.evening
    }

    /// 开学日 "YYYY/MM/DD"（手环按它推算教学周）
    pub fn start_date_str(&self) -> String {
        format!(
            "{}/{:02}/{:02}",
            self.start_year, self.start_month, self.start_day
        )
    }

    /// 全局节次 → 时间文案（如 "08:50-09:30"），节数之外返回 None
    pub fn section_time(&self, section: u32) -> Option<String> {
        if section == 0 || section > self.total_sections() {
            return None;
        }
        let mut offset = section - 1;
        let counts = [self.morning, self.afternoon, self.evening];
        for (p, count) in counts.iter().enumerate() {
            if offset < *count {
                let start = PERIOD_STARTS[p] + offset * (LESSON_MINUTES + BREAK_MINUTES);
                let end = start + LESSON_MINUTES;
                return Some(format!("{}-{}", hhmm(start), hhmm(end)));
            }
            offset -= *count;
        }
        None
    }

    /// `times` 字段：上午/下午/晚上 → {"1": "08:00-08:40", …}
    fn times_json(&self) -> serde_json::Value {
        let counts = [self.morning, self.afternoon, self.evening];
        let names = ["morning", "afternoon", "evening"];
        let mut out = serde_json::Map::new();
        for (p, count) in counts.iter().enumerate() {
            let mut slots = serde_json::Map::new();
            for i in 0..*count {
                let start = PERIOD_STARTS[p] + i * (LESSON_MINUTES + BREAK_MINUTES);
                slots.insert(
                    (i + 1).to_string(),
                    json!(format!("{}-{}", hhmm(start), hhmm(start + LESSON_MINUTES))),
                );
            }
            out.insert(names[p].to_string(), serde_json::Value::Object(slots));
        }
        serde_json::Value::Object(out)
    }

    /// 生成 v4 整表 JSON（不含 sentAt，交给 schedule::import_str 补）
    pub fn build_json(&self) -> Result<String, String> {
        if self.courses.is_empty() {
            return Err("还没有添加课程：先在「课程」里加一门课".into());
        }
        let total_sections = self.total_sections();
        if total_sections == 0 {
            return Err("上午/下午/晚上节数都是 0：至少要有 1 节".into());
        }
        if self.total_weeks == 0 {
            return Err("总周数不能为 0".into());
        }
        if !(1..=12).contains(&self.start_month) {
            return Err("开学日的月份要在 1–12 之间".into());
        }
        let max_day = days_in_month(self.start_year, self.start_month);
        if self.start_day < 1 || self.start_day > max_day {
            return Err(format!(
                "开学日不合法：{} 年 {} 月只有 {max_day} 天",
                self.start_year, self.start_month
            ));
        }

        let mut courses = Vec::with_capacity(self.courses.len());
        for (i, c) in self.courses.iter().enumerate() {
            let name = c.name.trim();
            if name.is_empty() {
                return Err(format!("第 {} 门课还没有填课程名称", i + 1));
            }
            if c.day_of_week < 1 || c.day_of_week > 7 {
                return Err(format!("「{name}」的星期取值非法"));
            }
            if c.start_section < 1 || c.end_section < c.start_section {
                return Err(format!("「{name}」的节次区间非法（起 {} 止 {}）", c.start_section, c.end_section));
            }
            if c.end_section > total_sections {
                return Err(format!(
                    "「{name}」上到第 {} 节，但每天只有 {total_sections} 节",
                    c.end_section
                ));
            }
            if c.start_week < 1 || c.end_week < c.start_week {
                return Err(format!("「{name}」的周次区间非法（起 {} 止 {}）", c.start_week, c.end_week));
            }
            if c.end_week > self.total_weeks {
                return Err(format!(
                    "「{name}」上到第 {} 周，超过总周数 {}",
                    c.end_week, self.total_weeks
                ));
            }
            let use_custom = c.uses_custom_time();
            if use_custom
                && (!is_valid_hhmm(&c.custom_start) || !is_valid_hhmm(&c.custom_end))
            {
                return Err(format!("「{name}」的自定义时间要两个都填，写成 HH:MM"));
            }

            // 手环端只要求整表内唯一，用下标编号即可（重名课程也不冲突）
            let id = format!("c{}", i + 1);

            courses.push(json!({
                "id": id,
                "name": name,
                "location": c.location.trim(),
                "teacher": c.teacher.trim(),
                "dayOfWeek": c.day_of_week,
                "startSection": c.start_section,
                "endSection": c.end_section,
                "isCustomTime": use_custom,
                "customStartTime": if use_custom { normalize_hhmm(&c.custom_start) } else { String::new() },
                "customEndTime": if use_custom { normalize_hhmm(&c.custom_end) } else { String::new() },
                "startWeek": c.start_week,
                "endWeek": c.end_week,
                "weekType": c.week_type,
                "selectedWeeks": [],
            }));
        }

        let payload = json!({
            "protocol": crate::schedule::PROTOCOL,
            "version": 4,
            "action": "replace",
            "schedule_name": if self.name.trim().is_empty() { "我的课表" } else { self.name.trim() },
            "settings": {
                "class_start_time": self.start_date_str(),
                "current_week": self.current_week.max(1),
                "total_weeks": self.total_weeks,
                "morning_sections": self.morning,
                "afternoon_sections": self.afternoon,
                "evening_sections": self.evening,
            },
            "times": self.times_json(),
            "courses": courses,
            "holidays": [],
        });
        serde_json::to_string(&payload).map_err(|e| format!("JSON 序列化失败：{e}"))
    }
}

fn hhmm(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// 该年该月有多少天（开学日的日选择器与校验都用它）
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 31,
    }
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// 宽松校验 "H:MM" / "HH:MM"（允许前后空白）
pub fn is_valid_hhmm(s: &str) -> bool {
    let s = s.trim();
    let Some((h, m)) = s.split_once(':') else {
        return false;
    };
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return false;
    }
    let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>()) else {
        return false;
    };
    h < 24 && m < 60
}

/// 把合法时间补成 "HH:MM"（非法原样返回，交给校验去报错）
pub fn normalize_hhmm(s: &str) -> String {
    if !is_valid_hhmm(s) {
        return s.trim().to_string();
    }
    let (h, m) = s.trim().split_once(':').unwrap_or(("0", "00"));
    format!(
        "{:02}:{:02}",
        h.parse::<u32>().unwrap_or(0),
        m.parse::<u32>().unwrap_or(0)
    )
}

/// 今天的日期（本地系统时钟的 UTC 日期，够用于「开学日」默认值）
pub fn today_ymd() -> (i32, u32, u32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    civil_from_days((secs / 86_400) as i64)
}

/// Howard Hinnant 的 civil_from_days：1970-01-01 起的天数 → (年, 月, 日)
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn draft_with_one_course() -> ScheduleDraft {
        let mut d = ScheduleDraft {
            name: "手建课表".into(),
            start_year: 2026,
            start_month: 9,
            start_day: 13,
            total_weeks: 18,
            current_week: 3,
            ..ScheduleDraft::default()
        };
        d.courses.push(CourseDraft {
            name: "高等数学".into(),
            location: "A101".into(),
            teacher: "张老师".into(),
            day_of_week: 1,
            start_section: 1,
            end_section: 2,
            start_week: 2,
            end_week: 12,
            week_type: 0,
            ..CourseDraft::default()
        });
        d
    }

    #[test]
    fn builds_full_v4_table() {
        let d = draft_with_one_course();
        let text = d.build_json().unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["protocol"], "nexio.schedule");
        assert_eq!(v["version"], 4);
        assert_eq!(v["action"], "replace");
        assert_eq!(v["schedule_name"], "手建课表");
        assert_eq!(v["settings"]["class_start_time"], "2026/09/13");
        assert_eq!(v["settings"]["total_weeks"], 18);
        assert_eq!(v["settings"]["morning_sections"], 6);
        assert_eq!(v["times"]["morning"]["1"], "08:00-08:40");
        assert_eq!(v["times"]["morning"]["2"], "08:50-09:30");
        // 下午第一节课紧接上午节数之后（全局第 7 节）
        assert_eq!(v["times"]["afternoon"]["1"], "14:00-14:40");
        let c = &v["courses"][0];
        assert_eq!(c["id"], "c1");
        assert_eq!(c["name"], "高等数学");
        assert_eq!(c["dayOfWeek"], 1);
        assert_eq!(c["startSection"], 1);
        assert_eq!(c["endSection"], 2);
        assert_eq!(c["isCustomTime"], false);
        assert_eq!(c["selectedWeeks"], json!([]));
        assert_eq!(v["holidays"], json!([]));
        // 生成结果必须能过统一归一化
        assert!(crate::schedule::import_str(&text).is_ok());
    }

    #[test]
    fn section_time_maps_across_periods() {
        let d = ScheduleDraft::default(); // 6 / 5 / 3
        assert_eq!(d.total_sections(), 14);
        assert_eq!(d.section_time(1).unwrap(), "08:00-08:40");
        assert_eq!(d.section_time(6).unwrap(), "12:10-12:50");
        assert_eq!(d.section_time(7).unwrap(), "14:00-14:40");
        assert_eq!(d.section_time(12).unwrap(), "19:00-19:40");
        assert_eq!(d.section_time(14).unwrap(), "20:40-21:20");
        assert!(d.section_time(0).is_none());
        assert!(d.section_time(15).is_none());
    }

    #[test]
    fn empty_course_list_rejected() {
        let d = ScheduleDraft::default();
        let err = d.build_json().unwrap_err();
        assert!(err.contains("还没有添加课程"), "{err}");
    }

    #[test]
    fn course_over_daily_sections_rejected() {
        let mut d = draft_with_one_course();
        d.morning = 2;
        d.afternoon = 1;
        d.evening = 0;
        d.courses[0].end_section = 5;
        let err = d.build_json().unwrap_err();
        assert!(err.contains("每天只有 3 节"), "{err}");
    }

    #[test]
    fn course_over_total_weeks_rejected() {
        let mut d = draft_with_one_course();
        d.total_weeks = 8;
        d.courses[0].end_week = 12;
        let err = d.build_json().unwrap_err();
        assert!(err.contains("超过总周数"), "{err}");
    }

    #[test]
    fn unnamed_course_rejected() {
        let mut d = draft_with_one_course();
        d.courses[0].name = "   ".into();
        let err = d.build_json().unwrap_err();
        assert!(err.contains("课程名称"), "{err}");
    }

    #[test]
    fn custom_time_course() {
        let mut d = draft_with_one_course();
        // 两个输入框填了就算自定义时间（不需要额外的开关）
        d.courses[0].custom_start = "9:30".into();
        d.courses[0].custom_end = "20:30".into();
        let v: Value = serde_json::from_str(&d.build_json().unwrap()).unwrap();
        assert_eq!(v["courses"][0]["isCustomTime"], true);
        assert_eq!(v["courses"][0]["customStartTime"], "09:30");
        assert_eq!(v["courses"][0]["customEndTime"], "20:30");
    }

    #[test]
    fn empty_custom_time_means_by_section() {
        let d = draft_with_one_course();
        let v: Value = serde_json::from_str(&d.build_json().unwrap()).unwrap();
        assert_eq!(v["courses"][0]["isCustomTime"], false);
        assert_eq!(v["courses"][0]["customStartTime"], "");
    }

    #[test]
    fn bad_custom_time_rejected() {
        let mut d = draft_with_one_course();
        d.courses[0].custom_start = "25:00".into();
        d.courses[0].custom_end = "20:30".into();
        assert!(d.build_json().unwrap_err().contains("HH:MM"));
        // 只填一半也要报错，避免半截数据推到手环
        let mut d = draft_with_one_course();
        d.courses[0].custom_start = "19:30".into();
        assert!(d.build_json().unwrap_err().contains("HH:MM"));
    }

    #[test]
    fn weekday_and_week_type_names() {
        let mut c = CourseDraft {
            day_of_week: 7,
            ..CourseDraft::default()
        };
        assert_eq!(c.weekday_name(), "周日");
        c.week_type = 2;
        assert_eq!(c.week_type_name(), "双周");
        c.day_of_week = 99;
        assert_eq!(c.weekday_name(), "周一");
    }

    #[test]
    fn detail_line_mentions_sections_and_weeks() {
        let c = CourseDraft {
            name: "数据结构".into(),
            location: "C303".into(),
            teacher: "王老师".into(),
            day_of_week: 2,
            start_section: 1,
            end_section: 2,
            start_week: 1,
            end_week: 16,
            week_type: 1,
            ..CourseDraft::default()
        };
        let line = c.detail_line(14);
        assert!(line.contains("周二"));
        assert!(line.contains("第1-2节"));
        assert!(line.contains("1–16周"));
        assert!(line.contains("单周"));
        assert!(line.contains("C303"));
        assert!(line.contains("王老师"));
        assert_eq!(section_label(3, 3, 14), "第3节");
    }

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(2026, 1), 31);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2026, 4), 30);
        assert!(is_leap_year(2024) && !is_leap_year(2026));
    }

    #[test]
    fn hhmm_validation() {
        for ok in ["08:00", "8:00", "23:59", " 09:05 "] {
            assert!(is_valid_hhmm(ok), "{ok} 应该合法");
        }
        for bad in ["", "8", "08:0", "24:00", "08:60", "aa:bb", "8:0a"] {
            assert!(!is_valid_hhmm(bad), "{bad} 应该非法");
        }
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_709), (2026, 9, 13));
        let (y, m, d) = today_ymd();
        assert!((2024..2200).contains(&y), "today_ymd 返回了奇怪的年份 {y}");
        assert!((1..=12).contains(&m));
        assert!((1..=31).contains(&d));
    }

    #[test]
    fn default_draft_is_pushable_after_naming_course() {
        let mut d = ScheduleDraft::default();
        let mut c = CourseDraft::new_in(d.total_weeks);
        c.name = "线性代数".into();
        d.courses.push(c);
        let text = d.build_json().unwrap();
        let imported = crate::schedule::import_str(&text).unwrap();
        assert_eq!(imported.summary.courses, 1);
        assert!(imported.summary.warnings.is_empty(), "{:?}", imported.summary.warnings);
        assert_eq!(imported.summary.class_start_time, d.start_date_str());
    }

    #[test]
    fn fresh_course_needs_a_name() {
        // 刚「添加课程」时还没有名字：生成课表要给得出明确提示
        let mut d = ScheduleDraft::default();
        d.courses.push(CourseDraft::new_in(d.total_weeks));
        assert!(d.build_json().unwrap_err().contains("课程名称"));
    }
}
