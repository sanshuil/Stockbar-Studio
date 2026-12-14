//! 新浪财经行情：A股（sh/sz/bj）与美股（gb_xxx），返回 GBK 编码文本。

use crate::models::Quote;
use crate::services::{decode_gbk, http_client, parse_f64};

const QUOTE_URL: &str = "https://hq.sinajs.cn/list=";
const REFERER: &str = "https://finance.sina.com.cn";

/// 批量拉取行情，`codes` 为新浪代码，如 `sh600519` / `gb_aapl`。
pub async fn fetch_quotes(codes: &[String]) -> Result<Vec<Quote>, String> {
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!("{}{}", QUOTE_URL, codes.join(","));
    let bytes = http_client()?
        .get(url)
        .header("Referer", REFERER)
        .send()
        .await
        .map_err(|e| format!("新浪行情请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("新浪行情返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取新浪行情失败: {e}"))?;
    Ok(parse_quotes(&decode_gbk(&bytes)))
}

/// 解析 `var hq_str_xxx="字段1,字段2,...";` 格式的行情文本。
fn parse_quotes(text: &str) -> Vec<Quote> {
    let mut quotes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((head, body)) = line.split_once('=') else {
            continue;
        };
        let Some(code) = head.strip_prefix("var hq_str_") else {
            continue;
        };
        let payload = body.trim().trim_end_matches(';').trim().trim_matches('"');
        if payload.is_empty() {
            continue;
        }
        let fields: Vec<&str> = payload.split(',').collect();
        let quote = if code.starts_with("gb_") {
            parse_us_quote(code, &fields)
        } else {
            parse_cn_quote(code, &fields)
        };
        if let Some(quote) = quote {
            quotes.push(quote);
        }
    }
    quotes
}

/// A股字段：1 今开、2 昨收、3 现价、30 日期、31 时间。
fn parse_cn_quote(code: &str, fields: &[&str]) -> Option<Quote> {
    let price = parse_f64(fields, 3)?;
    let prev_close = parse_f64(fields, 2).unwrap_or(price);
    let change_percent = if prev_close > 0.0 {
        (price - prev_close) / prev_close * 100.0
    } else {
        0.0
    };
    let updated_at = match (fields.get(30), fields.get(31)) {
        (Some(date), Some(time)) if !date.is_empty() && !time.is_empty() => {
            format!("{} {}", date.trim(), time.trim())
        }
        _ => now_string(),
    };
    Some(Quote {
        symbol: code.to_string(),
        price,
        change_percent,
        session: String::new(),
        session_price: None,
        session_change: None,
        updated_at,
    })
}

/// 美股字段（新浪 `gb_*` 实测）：
/// - 1: 常规盘现价 / 收盘价
/// - 2: 常规盘涨跌幅（%）
/// - 3: 北京时间最新更新时间（盘外交易也会实时推进）
/// - 21: 盘外现价（盘前 / 盘后 / 23/5 夜盘）
/// - 22: 盘外涨跌幅（%）
/// - 23: 盘外涨跌额（$）
/// - 24: 盘外美东时间，如 `Dec 13 09:06PM EST`
/// - 25: 常规盘美东时间，如 `Dec 11 04:00PM EST`
fn parse_us_quote(code: &str, fields: &[&str]) -> Option<Quote> {
    let price = parse_f64(fields, 1)?;
    let change_percent = parse_f64(fields, 2).unwrap_or(0.0);

    let ext_price = parse_f64(fields, 21).filter(|p| *p > 0.0);
    let ext_change = parse_f64(fields, 22).or_else(|| {
        ext_price.and_then(|ep| {
            if price > 0.0 {
                Some((ep - price) / price * 100.0)
            } else {
                None
            }
        })
    });
    let ext_time_raw = fields.get(24).map(|s| s.trim()).unwrap_or("");
    let reg_time_raw = fields.get(25).map(|s| s.trim()).unwrap_or("");

    let (session, session_price, session_change) =
        match (ext_price, ext_change, parse_us_et_stamp(ext_time_raw)) {
            (Some(ep), Some(ec), Some(ext_stamp)) => {
                // 仅当盘外时间戳不早于常规盘时间戳，才说明当前处于盘前/盘后/夜盘活跃态
                let is_fresher_than_regular = parse_us_et_stamp(reg_time_raw)
                    .map(|reg_stamp| {
                        compare_et_stamp(ext_stamp, reg_stamp) != std::cmp::Ordering::Less
                    })
                    .unwrap_or(true);
                if is_fresher_than_regular {
                    let label = classify_us_extended_session(ext_stamp.2);
                    (
                        format!("{} {:.2} {:+.2}%", label, ep, ec),
                        Some(ep),
                        Some(ec),
                    )
                } else {
                    (String::new(), None, None)
                }
            }
            _ => (String::new(), None, None),
        };

    let updated_at = fields
        .get(3)
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().to_string())
        .unwrap_or_else(now_string);
    Some(Quote {
        symbol: code.to_string(),
        price,
        change_percent,
        session,
        session_price,
        session_change,
        updated_at,
    })
}

/// 解析新浪美东时间戳，如 `"Dec 13 09:06PM EST"` → `(month 1..=12, day 1..=31, minute_of_day 0..1440)`。
fn parse_us_et_stamp(raw: &str) -> Option<(u32, u32, u32)> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 3 {
        return None;
    }
    let month = match parts[0] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let day: u32 = parts[1].trim_end_matches(',').parse().ok()?;
    let time_tok = parts[2];
    let (clock, is_pm) = if let Some(c) = time_tok.strip_suffix("PM") {
        (c, true)
    } else if let Some(c) = time_tok.strip_suffix("AM") {
        (c, false)
    } else {
        return None;
    };
    let (hh, mm) = clock.split_once(':')?;
    let mut hour: u32 = hh.parse().ok()?;
    let minute: u32 = mm.parse().ok()?;
    if hour == 12 {
        hour = if is_pm { 12 } else { 0 };
    } else if is_pm {
        hour += 12;
    }
    if hour >= 24 || minute >= 60 {
        return None;
    }
    Some((month, day, hour * 60 + minute))
}

/// 跨年安全比较两个 `(month, day, minute_of_day)` 时间戳（处理 Dec 31 vs Jan 01）。
fn compare_et_stamp(a: (u32, u32, u32), b: (u32, u32, u32)) -> std::cmp::Ordering {
    if a.0 == 1 && b.0 == 12 {
        return std::cmp::Ordering::Greater;
    }
    if a.0 == 12 && b.0 == 1 {
        return std::cmp::Ordering::Less;
    }
    a.cmp(&b)
}

/// 依据美股 23/5 交易规则对美东盘外时间分类：
/// - 04:00–09:29 ET: 盘前
/// - 16:00–20:00 ET: 盘后
/// - 20:01–23:59 / 00:00–03:59 ET: 夜盘
fn classify_us_extended_session(minute_of_day: u32) -> &'static str {
    if (4 * 60..9 * 60 + 30).contains(&minute_of_day) {
        "盘前"
    } else if (16 * 60..=20 * 60).contains(&minute_of_day) {
        "盘后"
    } else {
        "夜盘"
    }
}

fn now_string() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}
