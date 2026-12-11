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
        let payload = body
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_matches('"');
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
        updated_at,
    })
}

/// 美股字段：1 现价、2 涨跌幅、3 时间、21 盘外价、23 盘外涨跌幅、24 盘外时间。
fn parse_us_quote(code: &str, fields: &[&str]) -> Option<Quote> {
    let price = parse_f64(fields, 1)?;
    let change_percent = parse_f64(fields, 2).unwrap_or(0.0);
    let (session, session_price) = match (parse_f64(fields, 21), parse_f64(fields, 23)) {
        (Some(extended_price), Some(extended_change))
            if extended_price > 0.0 && extended_change.abs() > 0.001 =>
        {
            let is_after_hours = fields
                .get(24)
                .map(|value| value.contains("PM"))
                .unwrap_or(false);
            let label = if is_after_hours { "盘后" } else { "盘前" };
            (
                format!(
                    "{} {:.2} {:+.2}%",
                    label, extended_price, extended_change
                ),
                Some(extended_price),
            )
        }
        _ => (String::new(), None),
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
        updated_at,
    })
}

fn now_string() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}
