//! Yahoo Finance 美股分时数据：1 分钟粒度、1 日区间，覆盖 04:00-20:00 美东盘前盘后。

use crate::models::ChartPoint;
use crate::services::http_client;
use chrono::{DateTime, FixedOffset};
use serde_json::Value;

const CHART_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";

/// `symbol` 接受 `us_aapl` / `gb_aapl` / `AAPL` 等写法。
pub async fn fetch_chart(symbol: &str) -> Result<Vec<ChartPoint>, String> {
    let ticker = us_ticker(symbol)?;
    // includePrePost=true 才会返回盘前/盘后/夜盘分钟线（美股 23/5）
    let url = format!("{CHART_URL}{ticker}?interval=1m&range=1d&includePrePost=true");
    let bytes = http_client()?
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Yahoo 分时请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Yahoo 分时返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取 Yahoo 分时失败: {e}"))?;
    let json: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 Yahoo 分时数据失败: {e}"))?;
    parse_chart(&json)
}

/// `us_aapl` / `gb_aapl` / `AAPL.OQ` -> `AAPL`。
pub(crate) fn us_ticker(symbol: &str) -> Result<String, String> {
    let raw = symbol.trim().to_uppercase();
    let raw = raw
        .strip_prefix("US_")
        .or_else(|| raw.strip_prefix("GB_"))
        .unwrap_or(&raw);
    // 兼容历史带交易所后缀的美股代码（如 us_rklb.oq），Yahoo 只认纯 ticker
    let ticker = strip_exchange_suffix(raw);
    if ticker.is_empty() {
        return Err("股票代码不能为空".to_string());
    }
    Ok(ticker.to_string())
}

/// 剥离 Yahoo 不识别的交易所后缀：`.OQ` / `.N` / `.AM` 等。
fn strip_exchange_suffix(ticker: &str) -> &str {
    for suffix in [".OQ", ".N", ".AM", ".A", ".O", ".K", ".P", ".US"] {
        if let Some(base) = ticker.strip_suffix(suffix) {
            if !base.is_empty() {
                return base;
            }
        }
    }
    ticker
}

/// 用 meta.gmtoffset 转美东时间，避免额外引入时区数据库。
fn parse_chart(json: &Value) -> Result<Vec<ChartPoint>, String> {
    let result = json
        .pointer("/chart/result/0")
        .ok_or_else(|| "Yahoo 分时数据没有结果".to_string())?;
    let timestamps = result
        .get("timestamp")
        .and_then(Value::as_array)
        .ok_or_else(|| "Yahoo 分时数据没有时间戳".to_string())?;
    let closes = result
        .pointer("/indicators/quote/0/close")
        .and_then(Value::as_array)
        .ok_or_else(|| "Yahoo 分时数据没有收盘价".to_string())?;
    let offset_seconds = result
        .pointer("/meta/gmtoffset")
        .and_then(Value::as_i64)
        .unwrap_or(-5 * 3600);
    let timezone = FixedOffset::east_opt(offset_seconds as i32)
        .unwrap_or_else(|| FixedOffset::west_opt(5 * 3600).expect("固定时区偏移有效"));

    let mut points = Vec::new();
    let mut sum = 0.0;
    for (timestamp, close) in timestamps.iter().zip(closes.iter()) {
        let (Some(ts), Some(price)) = (timestamp.as_i64(), close.as_f64()) else {
            continue;
        };
        if price <= 0.0 || !price.is_finite() {
            continue;
        }
        sum += price;
        let time = DateTime::from_timestamp(ts, 0)
            .map(|dt| dt.with_timezone(&timezone).format("%H:%M").to_string())
            .unwrap_or_default();
        points.push(ChartPoint {
            time,
            price,
            avg_price: sum / (points.len() as f64 + 1.0),
        });
    }
    if points.is_empty() {
        return Err("Yahoo 分时数据为空".to_string());
    }
    Ok(points)
}
