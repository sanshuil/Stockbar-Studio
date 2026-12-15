//! 个股 K 线（蜡烛）数据。
//!
//! - A股：腾讯 `fqkline`（日/周/月，前复权）与 `mkline`（1/5/15 分钟）。
//! - 港股：日/周/月走腾讯 `fqkline`；腾讯港股分钟线不可用，分钟线走 Yahoo。
//! - 美股：全部走 Yahoo（腾讯美股代码需交易所后缀，不稳定）。

use crate::models::{Candle, KlinePeriod, KlineSeries, Market};
use crate::services::{http_client, yahoo};
use chrono::{DateTime, FixedOffset};
use serde_json::Value;

const TENCENT_FQKLINE_URL: &str = "https://web.ifzq.gtimg.cn/appstock/app/fqkline/get?param=";
const TENCENT_MKLINE_URL: &str = "https://ifzq.gtimg.cn/appstock/app/kline/mkline?param=";
const TENCENT_REFERER: &str = "https://gu.qq.com/";
const YAHOO_CHART_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";

/// 各周期最多保留的根数（前端再按 30/60/120/全部 裁剪）。
fn max_candles(period: KlinePeriod) -> usize {
    match period {
        KlinePeriod::Week => 200,
        KlinePeriod::Month => 120,
        _ => 320,
    }
}

/// 入口：`code` 为已规范化的行情代码（A股 `sh600519`、港股 `hk00700`、美股 `AAPL` 等原始写法）。
pub async fn fetch_kline(
    symbol: &str,
    code: &str,
    market: Market,
    period: KlinePeriod,
) -> Result<KlineSeries, String> {
    let candles = match (market, period.is_intraday()) {
        (Market::CN, _) | (Market::HK, false) => fetch_tencent(code, market, period).await?,
        (Market::HK, true) => fetch_hk_intraday(code, period).await?,
        (Market::US, _) => fetch_yahoo(&yahoo::us_ticker(code)?, period).await?,
    };
    if candles.is_empty() {
        return Err("K 线数据为空".to_string());
    }
    Ok(KlineSeries::new(
        symbol.to_string(),
        market,
        period,
        candles,
    ))
}

/// 腾讯 K 线：日/周/月走前复权接口，分钟线走 mkline。
async fn fetch_tencent(
    code: &str,
    market: Market,
    period: KlinePeriod,
) -> Result<Vec<Candle>, String> {
    let limit = max_candles(period);
    let url = if period.is_intraday() {
        format!("{TENCENT_MKLINE_URL}{code},{},,{limit}", period.as_str())
    } else {
        format!(
            "{TENCENT_FQKLINE_URL}{code},{},,,{limit},qfq",
            period.as_str()
        )
    };
    let bytes = http_client()?
        .get(url)
        .header("Referer", TENCENT_REFERER)
        .send()
        .await
        .map_err(|e| format!("腾讯 K 线请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("腾讯 K 线返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取腾讯 K 线失败: {e}"))?;
    let json: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析腾讯 K 线失败: {e}"))?;
    // A股成交量单位为「手」，统一换算成股；港股本身就是股。
    let volume_unit = if market == Market::CN { 100.0 } else { 1.0 };
    let mut candles = parse_tencent_candles(&json, code, period, volume_unit)?;
    keep_last(&mut candles, limit);
    Ok(candles)
}

/// 解析腾讯 K 线：每行 `[时间, 开, 收, 高, 低, 量, ...]`。
/// 日线数组的键名为 `qfqday`（A股复权）或 `day`（港股 / 无复权），周、月同理。
fn parse_tencent_candles(
    json: &Value,
    code: &str,
    period: KlinePeriod,
    volume_unit: f64,
) -> Result<Vec<Candle>, String> {
    if json.get("code").and_then(Value::as_i64).unwrap_or(0) != 0 {
        let msg = json
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("未知错误");
        return Err(format!("腾讯 K 线返回错误: {msg}"));
    }
    let node = json
        .pointer(&format!("/data/{code}"))
        .ok_or_else(|| "腾讯 K 线数据中没有该代码".to_string())?;
    let key = period.as_str();
    let rows = node
        .get(format!("qfq{key}"))
        .or_else(|| node.get(key))
        .and_then(Value::as_array)
        .ok_or_else(|| "腾讯 K 线数据中没有数据点".to_string())?;

    let num = |row: &[Value], i: usize| -> Option<f64> {
        let v = row.get(i)?;
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            .filter(|x: &f64| x.is_finite())
    };
    let mut candles = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(row) = row.as_array() else { continue };
        let Some(raw_time) = row.first().and_then(Value::as_str) else {
            continue;
        };
        let (Some(open), Some(close), Some(high), Some(low)) =
            (num(row, 1), num(row, 2), num(row, 3), num(row, 4))
        else {
            continue;
        };
        if open <= 0.0 || close <= 0.0 || high <= 0.0 || low <= 0.0 {
            continue;
        }
        candles.push(Candle {
            label: tencent_label(raw_time),
            open,
            close,
            high,
            low,
            volume: num(row, 5).unwrap_or(0.0) * volume_unit,
        });
    }
    Ok(candles)
}

/// `202612151355` -> `12-15 13:55`；日期 `2026-12-15` 原样返回。
fn tencent_label(raw: &str) -> String {
    let value = raw.trim();
    if value.len() == 12 && value.bytes().all(|b| b.is_ascii_digit()) {
        format!(
            "{}-{} {}:{}",
            &value[4..6],
            &value[6..8],
            &value[8..10],
            &value[10..12]
        )
    } else {
        value.to_string()
    }
}

/// 港股分钟线：腾讯 mkline 不支持港股，改用 Yahoo（`hk00700` -> `0700.HK`）。
async fn fetch_hk_intraday(code: &str, period: KlinePeriod) -> Result<Vec<Candle>, String> {
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() {
        return Err("港股代码不能为空".to_string());
    }
    fetch_yahoo(&format!("{trimmed:0>4}.HK"), period).await
}

/// Yahoo K 线：常规交易时段，不含盘前盘后。
async fn fetch_yahoo(ticker: &str, period: KlinePeriod) -> Result<Vec<Candle>, String> {
    let (interval, range) = match period {
        KlinePeriod::M1 => ("1m", "5d"),
        KlinePeriod::M5 => ("5m", "1mo"),
        KlinePeriod::M15 => ("15m", "1mo"),
        KlinePeriod::Day => ("1d", "2y"),
        KlinePeriod::Week => ("1wk", "5y"),
        KlinePeriod::Month => ("1mo", "10y"),
    };
    let url = format!("{YAHOO_CHART_URL}{ticker}?interval={interval}&range={range}");
    let bytes = http_client()?
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Yahoo K 线请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Yahoo K 线返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取 Yahoo K 线失败: {e}"))?;
    let json: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 Yahoo K 线失败: {e}"))?;
    let mut candles = parse_yahoo_candles(&json, period)?;
    keep_last(&mut candles, max_candles(period));
    Ok(candles)
}

/// 解析 Yahoo chart：时间戳按 meta.gmtoffset 转交易所本地时间，跳过空值行。
fn parse_yahoo_candles(json: &Value, period: KlinePeriod) -> Result<Vec<Candle>, String> {
    let result = json
        .pointer("/chart/result/0")
        .ok_or_else(|| "Yahoo K 线数据没有结果".to_string())?;
    let timestamps = result
        .get("timestamp")
        .and_then(Value::as_array)
        .ok_or_else(|| "Yahoo K 线数据没有时间戳".to_string())?;
    let quote = result
        .pointer("/indicators/quote/0")
        .ok_or_else(|| "Yahoo K 线数据没有行情".to_string())?;
    let series = |name: &str| quote.get(name).and_then(Value::as_array);
    let (Some(opens), Some(closes), Some(highs), Some(lows)) = (
        series("open"),
        series("close"),
        series("high"),
        series("low"),
    ) else {
        return Err("Yahoo K 线数据缺少开高低收".to_string());
    };
    let volumes = series("volume");
    let offset_seconds = result
        .pointer("/meta/gmtoffset")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let timezone = FixedOffset::east_opt(offset_seconds as i32)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("零时区偏移有效"));
    let format = if period.is_intraday() {
        "%m-%d %H:%M"
    } else {
        "%Y-%m-%d"
    };

    let at = |values: &Vec<Value>, i: usize| values.get(i).and_then(Value::as_f64);
    let mut candles = Vec::with_capacity(timestamps.len());
    for (i, ts) in timestamps.iter().enumerate() {
        let Some(ts) = ts.as_i64() else { continue };
        let (Some(open), Some(close), Some(high), Some(low)) =
            (at(opens, i), at(closes, i), at(highs, i), at(lows, i))
        else {
            continue;
        };
        if open <= 0.0 || close <= 0.0 || high <= 0.0 || low <= 0.0 {
            continue;
        }
        let Some(dt) = DateTime::from_timestamp(ts, 0) else {
            continue;
        };
        candles.push(Candle {
            label: dt.with_timezone(&timezone).format(format).to_string(),
            open,
            close,
            high,
            low,
            volume: volumes.and_then(|v| at(v, i)).unwrap_or(0.0),
        });
    }
    Ok(candles)
}

fn keep_last(candles: &mut Vec<Candle>, limit: usize) {
    if candles.len() > limit {
        candles.drain(..candles.len() - limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_tencent_qfq_day_and_converts_lots() {
        let data = json!({"code":0,"data":{"sh600519":{"qfqday":[
            ["2026-12-14","1535.000","1539.800","1549.890","1533.010","27609.000"],
            ["2026-12-15","1535.80","1522.99","1558.73","1521.88","28171"]
        ]}}});
        let c = parse_tencent_candles(&data, "sh600519", KlinePeriod::Day, 100.0).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].label, "2026-12-15");
        assert_eq!(c[1].open, 1535.80);
        assert_eq!(c[1].close, 1522.99);
        assert_eq!(c[1].volume, 2_817_100.0);
    }

    #[test]
    fn parses_tencent_hk_plain_key_and_minutes() {
        let hk = json!({"code":0,"data":{"hk00700":{"week":[
            ["2026-12-15","354.000","345.800","356.600","343.400","27606914"]
        ]}}});
        let c = parse_tencent_candles(&hk, "hk00700", KlinePeriod::Week, 1.0).unwrap();
        assert_eq!(c[0].volume, 27_606_914.0);

        let m5 = json!({"code":0,"data":{"sh600519":{"m5":[
            ["202612151355","1526.60","1524.10","1527.08","1523.00","987.00",{},"0.79"]
        ]}}});
        let c = parse_tencent_candles(&m5, "sh600519", KlinePeriod::M5, 100.0).unwrap();
        assert_eq!(c[0].label, "12-15 13:55");
    }

    #[test]
    fn tencent_error_code_is_reported() {
        let bad = json!({"code":-1,"msg":"param error","data":[]});
        assert!(parse_tencent_candles(&bad, "hk00700", KlinePeriod::M5, 1.0)
            .unwrap_err()
            .contains("param error"));
    }

    #[test]
    fn parses_yahoo_and_skips_nulls() {
        let data = json!({"chart":{"result":[{
            "meta":{"gmtoffset":-18000},
            "timestamp":[1797282000, 1797368400],
            "indicators":{"quote":[{
                "open":[339.73, null], "close":[332.67, null],
                "high":[340.46, null], "low":[331.28, null], "volume":[46800344, null]
            }]}
        }]}});
        let c = parse_yahoo_candles(&data, KlinePeriod::Day).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].volume, 46_800_344.0);
        assert_eq!(c[0].label.len(), 10);
    }

    #[test]
    fn series_stats_use_first_open() {
        let candle = |o: f64, c: f64| Candle {
            label: String::new(),
            open: o,
            close: c,
            high: o.max(c) + 1.0,
            low: o.min(c) - 1.0,
            volume: 10.0,
        };
        let s = KlineSeries::new(
            "x".into(),
            Market::CN,
            KlinePeriod::Day,
            vec![candle(100.0, 105.0), candle(105.0, 110.0)],
        );
        assert_eq!(s.base_price, 100.0);
        assert!((s.change_percent - 10.0).abs() < 1e-9);
        assert_eq!(s.high, 111.0);
        assert_eq!(s.low, 99.0);
        assert_eq!(s.volume, 20.0);
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    /// 联网冒烟测试：`cargo test --lib kline::live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_all_markets() {
        let cases = [
            ("sh600519", "sh600519", Market::CN),
            ("hk00700", "hk00700", Market::HK),
            ("us_aapl", "us_aapl", Market::US),
        ];
        let periods = [
            KlinePeriod::M1,
            KlinePeriod::M5,
            KlinePeriod::M15,
            KlinePeriod::Day,
            KlinePeriod::Week,
            KlinePeriod::Month,
        ];
        let mut failures = Vec::new();
        for (symbol, code, market) in cases {
            for period in periods {
                match fetch_kline(symbol, code, market, period).await {
                    Ok(s) => {
                        let (f, l) = (&s.candles[0], s.candles.last().unwrap());
                        println!(
                            "{symbol:9} {:5} {:3} 根 {} → {}  收 {:.2}  量 {:.0}  区间 {:+.2}%",
                            period.as_str(), s.candles.len(), f.label, l.label, l.close, l.volume, s.change_percent
                        );
                    }
                    Err(e) => failures.push(format!("{symbol} {}: {e}", period.as_str())),
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
