//! 腾讯财经行情：港股实时报价与 A股/港股分时数据。

use crate::models::{ChartPoint, Quote};
use crate::services::{decode_gbk, http_client, parse_f64};
use serde_json::Value;

const QUOTE_URL: &str = "https://qt.gtimg.cn/q=";
const MINUTE_URL: &str = "https://web.ifzq.gtimg.cn/appstock/app/minute/query?code=";

/// 批量拉取港股实时行情，codes 形如 `hk00700`。
/// 腾讯 `hk` 前缀带 15 分钟延时，请求时统一转为 `r_hk` 实时前缀；
/// 若个别代码 `r_hk` 无返回，自动回退一次原 `hk` 前缀补齐。
pub async fn fetch_quotes(codes: &[String]) -> Result<Vec<Quote>, String> {
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let realtime_codes: Vec<String> = codes
        .iter()
        .map(|code| {
            if code.starts_with("hk") {
                format!("r_{code}")
            } else {
                code.clone()
            }
        })
        .collect();
    let mut quotes = fetch_raw_quotes(&realtime_codes).await?;

    // 兜底：若个别港股 `r_hk` 未返回数据，用原代码补拉一次。
    let missing: Vec<String> = codes
        .iter()
        .filter(|code| !quotes.iter().any(|q| q.symbol == **code))
        .cloned()
        .collect();
    if !missing.is_empty() {
        if let Ok(fallback) = fetch_raw_quotes(&missing).await {
            quotes.extend(fallback);
        }
    }
    Ok(quotes)
}

async fn fetch_raw_quotes(codes: &[String]) -> Result<Vec<Quote>, String> {
    let url = format!("{}{}", QUOTE_URL, codes.join(","));
    let bytes = http_client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("腾讯行情请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("腾讯行情返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取腾讯行情失败: {e}"))?;
    Ok(parse_quotes(&decode_gbk(&bytes)))
}

/// 解析 `v_hk00700="..."` 或实时前缀 `v_r_hk00700="..."`。
fn parse_quotes(text: &str) -> Vec<Quote> {
    let mut quotes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((head, body)) = line.split_once('=') else {
            continue;
        };
        let Some(raw_code) = head.strip_prefix("v_") else {
            continue;
        };
        let code = raw_code.strip_prefix("r_").unwrap_or(raw_code);
        let payload = body
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_matches('"');
        if payload.is_empty() {
            continue;
        }
        let fields: Vec<&str> = payload.split('~').collect();
        // 字段：1 名称、2 代码、3 现价、4 昨收、30 时间、32 涨跌幅。
        let Some(price) = parse_f64(&fields, 3) else {
            continue;
        };
        let prev_close = parse_f64(&fields, 4).unwrap_or(price);
        let change_percent = if prev_close > 0.0 {
            (price - prev_close) / prev_close * 100.0
        } else {
            parse_f64(&fields, 32).unwrap_or(0.0)
        };
        let updated_at = fields
            .get(30)
            .filter(|value| !value.trim().is_empty())
            .map(|value| value.trim().replace('/', "-"))
            .unwrap_or_else(now_string);
        quotes.push(Quote {
            symbol: code.to_string(),
            price,
            change_percent,
            session: String::new(),
            session_price: None,
            session_change: None,
            updated_at,
        });
    }
    quotes
}

/// 拉取分时数据：每行「时间 现价 成交量 成交额」，均价取成交额/成交量。
pub async fn fetch_chart(code: &str) -> Result<Vec<ChartPoint>, String> {
    let url = format!("{}{}", MINUTE_URL, code);
    let bytes = http_client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("腾讯分时请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("腾讯分时返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取腾讯分时分失败: {e}"))?;
    let json: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("解析腾讯分时数据失败: {e}"))?;
    let path = format!("/data/{code}/data/data");
    let rows = json
        .pointer(&path)
        .and_then(Value::as_array)
        .ok_or_else(|| "腾讯分时数据中没有数据点".to_string())?;

    let mut points = Vec::new();
    let mut price_sum = 0.0;
    for row in rows {
        let Some(raw) = row.as_str() else {
            continue;
        };
        let cols: Vec<&str> = raw.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        let Some(price) = cols[1].parse::<f64>().ok().filter(|value| *value > 0.0) else {
            continue;
        };
        price_sum += price;
        let running_avg = price_sum / (points.len() as f64 + 1.0);
        let avg_price = minute_avg(&cols, price).unwrap_or(running_avg);
        // 解析结果异常时退化为当前价。
        let avg_price = if avg_price.is_finite() && avg_price > 0.0 {
            avg_price
        } else {
            price
        };
        points.push(ChartPoint {
            time: format_time(cols[0]),
            price,
            avg_price,
        });
    }
    Ok(points)
}

/// 从成交额/成交量反推均价：港股成交量单位为股，A股为手。
fn minute_avg(cols: &[&str], price: f64) -> Option<f64> {
    let plausible = |value: f64| value > 0.0 && (price * 0.5..=price * 2.0).contains(&value);
    // 部分接口会直接给出均价字段。
    for index in [3usize, 4] {
        if let Some(value) = cols.get(index).and_then(|v| v.parse::<f64>().ok()) {
            if plausible(value) {
                return Some(value);
            }
        }
    }
    let volume = cols.get(2)?.parse::<f64>().ok()?;
    let amount = cols.get(3)?.parse::<f64>().ok()?;
    if volume <= 0.0 {
        return None;
    }
    [1.0, 100.0]
        .iter()
        .map(|divisor| amount / (volume * divisor))
        .find(|value| plausible(*value))
}

/// `0930` -> `09:30`。
fn format_time(raw: &str) -> String {
    let value = raw.trim();
    if value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}:{}", &value[0..2], &value[2..4])
    } else {
        value.to_string()
    }
}

fn now_string() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}
