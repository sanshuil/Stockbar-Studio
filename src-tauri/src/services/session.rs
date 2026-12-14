//! 市场交易时段：A股 / 港股 / 美股（含 23/5 盘外时段）开收盘判断。
//! A/H 节假日未纳入，时间表按周一至周五近似；US DST 按美国法定切换时刻计算。

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Timelike, Utc, Weekday};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionPhase {
    Pre,
    Open,
    Lunch,
    Post,
    Night,
    Closed,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketSession {
    pub market: &'static str,
    pub label: &'static str,
    pub phase: SessionPhase,
    /// 当前是否处于可交易时段；菜单栏轮动按此过滤。
    pub trading: bool,
    /// 下一次常规盘开盘时间（本地时区描述）。
    pub next_open: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionsSnapshot {
    pub now_utc: String,
    pub now_asia_shanghai: String,
    pub now_us_eastern: String,
    /// 交易时间表按周一至周五推算；法定节假日未连接交易所日历。
    pub holiday_calendar_included: bool,
    pub markets: Vec<MarketSession>,
}

pub fn now_sessions() -> SessionsSnapshot {
    let now = Utc::now();
    let asia = now.with_timezone(&FixedOffset::east_opt(8 * 3600).expect("UTC+8 有效"));
    let et = now.with_timezone(&us_eastern_offset(now));
    SessionsSnapshot {
        now_utc: now.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        now_asia_shanghai: asia.format("%Y-%m-%d %H:%M:%S (+08)").to_string(),
        now_us_eastern: et.format("%Y-%m-%d %H:%M:%S (ET)").to_string(),
        holiday_calendar_included: false,
        markets: vec![cn_session(&asia), hk_session(&asia), us_session(&et)],
    }
}

pub fn market_trading(market: crate::models::Market) -> bool {
    let snapshot = now_sessions();
    match market {
        crate::models::Market::CN => snapshot.markets[0].trading,
        crate::models::Market::HK => snapshot.markets[1].trading,
        crate::models::Market::US => snapshot.markets[2].trading,
    }
}

fn minutes(h: u32, m: u32) -> u32 {
    h * 60 + m
}
fn weekday(d: Weekday) -> bool {
    !matches!(d, Weekday::Sat | Weekday::Sun)
}

/// A股：09:30-11:30 / 13:00-15:00；集合竞价与午休不算交易中。
fn cn_session(now: &DateTime<FixedOffset>) -> MarketSession {
    let m = minutes(now.hour(), now.minute());
    let trading = weekday(now.weekday())
        && ((m >= minutes(9, 30) && m < minutes(11, 30))
            || (m >= minutes(13, 0) && m < minutes(15, 0)));
    let phase = if trading {
        SessionPhase::Open
    } else if weekday(now.weekday()) && m >= minutes(11, 30) && m < minutes(13, 0) {
        SessionPhase::Lunch
    } else if weekday(now.weekday()) && m >= minutes(9, 15) && m < minutes(9, 30) {
        SessionPhase::Pre
    } else {
        SessionPhase::Closed
    };
    MarketSession {
        market: "cn",
        label: "A股",
        phase,
        trading,
        next_open: next_asia_regular_open(now),
    }
}

/// 港股：09:30-12:00 / 13:00-16:00；盘前与午休不算交易中。
fn hk_session(now: &DateTime<FixedOffset>) -> MarketSession {
    let m = minutes(now.hour(), now.minute());
    let trading = weekday(now.weekday())
        && ((m >= minutes(9, 30) && m < minutes(12, 0))
            || (m >= minutes(13, 0) && m < minutes(16, 0)));
    let phase = if trading {
        SessionPhase::Open
    } else if weekday(now.weekday()) && m >= minutes(12, 0) && m < minutes(13, 0) {
        SessionPhase::Lunch
    } else if weekday(now.weekday()) && m >= minutes(9, 0) && m < minutes(9, 30) {
        SessionPhase::Pre
    } else {
        SessionPhase::Closed
    };
    MarketSession {
        market: "hk",
        label: "港股",
        phase,
        trading,
        next_open: next_asia_regular_open(now),
    }
}

/// 美股：常规盘 09:30-16:00 ET；额外交易时段按 Stockbar 23/5 行情覆盖 04:00-20:00、21:00-次日 04:00。
/// 每日 20:00-21:00 ET 与周末休市。
fn us_session(now: &DateTime<FixedOffset>) -> MarketSession {
    let day = now.weekday();
    let m = minutes(now.hour(), now.minute());
    let trading = match day {
        // 周日 21:00 起美股夜盘；周一 00:00-04:00 是周日夜盘延续。
        Weekday::Sun => m >= minutes(21, 0),
        Weekday::Mon => m < minutes(20, 0),
        Weekday::Tue | Weekday::Wed | Weekday::Thu => !(m >= minutes(20, 0) && m < minutes(21, 0)),
        Weekday::Fri => m < minutes(20, 0),
        Weekday::Sat => false,
    };
    let phase = if !trading {
        SessionPhase::Closed
    } else if m < minutes(4, 0) || m >= minutes(21, 0) {
        SessionPhase::Night
    } else if m < minutes(9, 30) {
        SessionPhase::Pre
    } else if m < minutes(16, 0) {
        SessionPhase::Open
    } else {
        SessionPhase::Post
    };
    MarketSession {
        market: "us",
        label: "美股",
        phase,
        trading,
        next_open: next_us_regular_open(now),
    }
}

fn next_asia_regular_open(now: &DateTime<FixedOffset>) -> String {
    let m = minutes(now.hour(), now.minute());
    let today = weekday(now.weekday());
    if today && m < minutes(9, 30) {
        "今日 09:30 (+08)".to_string()
    } else if today && m < minutes(13, 0) {
        "今日 13:00 (+08)".to_string()
    } else if now.weekday() == Weekday::Fri {
        "周一 09:30 (+08)".to_string()
    } else {
        "下一交易日 09:30 (+08)".to_string()
    }
}

fn next_us_regular_open(now: &DateTime<FixedOffset>) -> String {
    let m = minutes(now.hour(), now.minute());
    if weekday(now.weekday()) && m < minutes(9, 30) {
        return "今日 09:30 (ET)".to_string();
    }
    match now.weekday() {
        Weekday::Mon => "周二 09:30 (ET)".to_string(),
        Weekday::Tue => "周三 09:30 (ET)".to_string(),
        Weekday::Wed => "周四 09:30 (ET)".to_string(),
        Weekday::Thu => "周五 09:30 (ET)".to_string(),
        Weekday::Fri | Weekday::Sat | Weekday::Sun => "周一 09:30 (ET)".to_string(),
    }
}

/// 美东夏令时：3 月第二个周日 07:00 UTC 开始，11 月第一个周日 06:00 UTC 结束。
fn us_eastern_offset(now: DateTime<Utc>) -> FixedOffset {
    let year = now.year();
    let start_day = nth_sunday(year, 3, 2);
    let end_day = nth_sunday(year, 11, 1);
    let start = Utc.with_ymd_and_hms(year, 3, start_day, 7, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(year, 11, end_day, 6, 0, 0).unwrap();
    let seconds = if now >= start && now < end {
        -4 * 3600
    } else {
        -5 * 3600
    };
    FixedOffset::east_opt(seconds).expect("美东偏移有效")
}

fn nth_sunday(year: i32, month: u32, n: u32) -> u32 {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("合法日期");
    let first_sunday = 1 + (7 - first.weekday().num_days_from_sunday()) % 7;
    first_sunday + (n - 1) * 7
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn cn_and_hk_market_hours() {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        assert!(cn_session(&tz.with_ymd_and_hms(2026, 12, 14, 10, 0, 0).unwrap()).trading);
        assert_eq!(
            cn_session(&tz.with_ymd_and_hms(2026, 12, 14, 12, 0, 0).unwrap()).phase,
            SessionPhase::Lunch
        );
        assert!(!cn_session(&tz.with_ymd_and_hms(2026, 12, 14, 15, 30, 0).unwrap()).trading);
        assert!(!cn_session(&tz.with_ymd_and_hms(2026, 12, 12, 10, 0, 0).unwrap()).trading);
        assert!(hk_session(&tz.with_ymd_and_hms(2026, 12, 14, 11, 30, 0).unwrap()).trading);
        assert_eq!(
            hk_session(&tz.with_ymd_and_hms(2026, 12, 14, 12, 30, 0).unwrap()).phase,
            SessionPhase::Lunch
        );
        assert!(!hk_session(&tz.with_ymd_and_hms(2026, 12, 14, 16, 30, 0).unwrap()).trading);
    }

    #[test]
    fn us_23h_weekly_schedule() {
        let tz = FixedOffset::west_opt(5 * 3600).unwrap();
        assert!(us_session(&tz.with_ymd_and_hms(2026, 12, 11, 19, 0, 0).unwrap()).trading);
        assert!(!us_session(&tz.with_ymd_and_hms(2026, 12, 11, 21, 0, 0).unwrap()).trading);
        assert!(!us_session(&tz.with_ymd_and_hms(2026, 12, 12, 10, 0, 0).unwrap()).trading);
        assert!(us_session(&tz.with_ymd_and_hms(2026, 12, 13, 22, 0, 0).unwrap()).trading);
        assert_eq!(
            us_session(&tz.with_ymd_and_hms(2026, 12, 9, 3, 0, 0).unwrap()).phase,
            SessionPhase::Night
        );
    }

    #[test]
    fn dst_boundary_is_computed_at_utc_transition_time() {
        let just_before = Utc.with_ymd_and_hms(2026, 3, 8, 6, 59, 59).unwrap();
        let at_start = Utc.with_ymd_and_hms(2026, 3, 8, 7, 0, 0).unwrap();
        assert_eq!(us_eastern_offset(just_before).local_minus_utc(), -5 * 3600);
        assert_eq!(us_eastern_offset(at_start).local_minus_utc(), -4 * 3600);
    }
}
