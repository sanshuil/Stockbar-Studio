//! 宽基 ETF 看板：用核心池成交额与主动买卖方向，推测「国家队」当日是否出手。
//!
//! 数据源：
//! - 实时报价：腾讯行情 `qt.gtimg.cn`（成交额、外盘/内盘、流通市值）
//! - 日 K 成交额：东方财富 `push2his` 日线（20 日均额、近 30 日迷你图）
//! - 同时点进度：东方财富 5 分钟线（近 20 个交易日，到此刻平均已走完的比例）
//!
//! 口径提示：主动净买入是逐笔成交方向的推算，不是资金净流入，也不是基金申赎；
//! 全部结论均为量价推测，不构成对任何机构当日交易的确认。

use crate::models::{EtfBoard, EtfRow};
use crate::services::{decode_gbk, http_client, parse_f64};
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};
use tokio::task::JoinSet;

const QUOTE_URL: &str = "https://qt.gtimg.cn/q=";
/// 新浪 5 分钟线：带真实成交金额，作为东方财富日线失效时的基准/进度数据源。
const SINA_KLINE_URL: &str =
    "https://quotes.sina.cn/cn/api/jsonp_v2.php/var%20_kline/CN_MarketDataService.getKLineData";
/// 同时点进度曲线的标的：取池内最活跃的一只，A股交易时段全市场一致，单标的即可代表。
const CURVE_SYMBOL: &str = "sh510300";
/// A股交易时段（北京时间，分钟数）：09:30 开盘，15:00 收盘。
const OPEN_MINUTES: u32 = 9 * 60 + 30;
const CLOSE_MINUTES: u32 = 15 * 60;

struct PoolItem {
    code: &'static str,
    index_name: &'static str,
    /// 宽基核心池：参与「国家队」合计口径。
    core: bool,
}

/// 观察池：宽基 ETF 为核心池，行业/跨境 ETF 仅作对照，不计入合计。
const POOL: &[PoolItem] = &[
    PoolItem {
        code: "sh510300",
        index_name: "沪深300",
        core: true,
    },
    PoolItem {
        code: "sh510330",
        index_name: "沪深300",
        core: true,
    },
    PoolItem {
        code: "sh510310",
        index_name: "沪深300",
        core: true,
    },
    PoolItem {
        code: "sz159919",
        index_name: "沪深300",
        core: true,
    },
    PoolItem {
        code: "sh510050",
        index_name: "上证50",
        core: true,
    },
    PoolItem {
        code: "sh510500",
        index_name: "中证500",
        core: true,
    },
    PoolItem {
        code: "sh512100",
        index_name: "中证1000",
        core: true,
    },
    PoolItem {
        code: "sz159845",
        index_name: "中证1000",
        core: true,
    },
    PoolItem {
        code: "sz159915",
        index_name: "创业板指",
        core: true,
    },
    PoolItem {
        code: "sh588000",
        index_name: "科创50",
        core: true,
    },
    PoolItem {
        code: "sh588080",
        index_name: "科创50",
        core: true,
    },
    PoolItem {
        code: "sh510180",
        index_name: "上证180",
        core: true,
    },
    PoolItem {
        code: "sz159901",
        index_name: "深证100",
        core: true,
    },
    PoolItem {
        code: "sh510880",
        index_name: "上证红利",
        core: true,
    },
    PoolItem {
        code: "sh512880",
        index_name: "中证全指证券",
        core: false,
    },
    PoolItem {
        code: "sh512480",
        index_name: "中证半导",
        core: false,
    },
    PoolItem {
        code: "sh512690",
        index_name: "中证酒",
        core: false,
    },
    PoolItem {
        code: "sh512400",
        index_name: "有色金属",
        core: false,
    },
    PoolItem {
        code: "sh513100",
        index_name: "纳斯达克100",
        core: false,
    },
    PoolItem {
        code: "sh513500",
        index_name: "标普500",
        core: false,
    },
    PoolItem {
        code: "sh512660",
        index_name: "中证军工",
        core: false,
    },
    PoolItem {
        code: "sh515050",
        index_name: "5G通信",
        core: false,
    },
];

/// 单只标的的日线基准：同一交易日只构建一次。
#[derive(Clone)]
struct BaselineEntry {
    date: String,
    /// 之前 20 个交易日的日均成交额（元）。
    avg20: f64,
    /// 之前 30 个交易日的每日成交额（元），旧 → 新。
    spark: Vec<f64>,
}

/// 同时点进度曲线：`HH:MM` → 到该时刻累计成交额占全天的平均比例。
#[derive(Clone)]
struct CurveEntry {
    date: String,
    points: Vec<(String, f64)>,
}

static BASELINE: OnceLock<Mutex<HashMap<String, BaselineEntry>>> = OnceLock::new();
static CURVE: OnceLock<Mutex<Option<CurveEntry>>> = OnceLock::new();

fn baseline_cache() -> &'static Mutex<HashMap<String, BaselineEntry>> {
    BASELINE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn curve_cache() -> &'static Mutex<Option<CurveEntry>> {
    CURVE.get_or_init(|| Mutex::new(None))
}

/// 北京时间。
fn bj_now() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
}

/// 拉取整个看板：实时行情 + 日线基准 + 同时点进度，三者并发。
pub async fn fetch_board() -> Result<EtfBoard, String> {
    let now = bj_now();
    let today = now.format("%Y-%m-%d").to_string();
    let codes: Vec<String> = POOL.iter().map(|p| p.code.to_string()).collect();

    let quotes_future = fetch_realtime(&codes);
    let curve_future = progress_curve(&today);
    let baseline_future = baselines(&today);

    let (quotes, curve, baselines) = tokio::join!(quotes_future, curve_future, baseline_future);
    // 冷启动偶发 TLS/代理抖动：失败后立即重试一次。
    let quotes = match quotes {
        Ok(q) => q,
        Err(first) => {
            tracing::warn!("ETF 实时行情首次请求失败，重试: {first}");
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            fetch_realtime(&codes)
                .await
                .map_err(|second| format!("{first}；重试仍失败: {second}"))?
        }
    };
    // 基准或进度曲线失败时看板仍可用，只是不给放量倍数与结论。
    let baselines = baselines.unwrap_or_default();

    let minutes = now.hour() * 60 + now.minute();
    let weekday = now.weekday().num_days_from_monday() < 5;
    let core_amount: f64 = POOL
        .iter()
        .filter(|p| p.core)
        .filter_map(|p| quotes.get(p.code))
        .map(|q| q.2)
        .sum();

    // 交易状态：休市 / 盘前 / 交易中 / 已收盘。开盘后成交额仍为 0 说明当日无交易（节假日）。
    let (state, mut progress) = if !weekday || (minutes >= OPEN_MINUTES && core_amount <= 0.0) {
        ("closed", 1.0)
    } else if minutes < OPEN_MINUTES {
        ("pre", 0.0)
    } else if minutes < CLOSE_MINUTES {
        ("trading", progress_at(curve.as_ref(), now))
    } else {
        ("closed", 1.0)
    };
    // 开盘头几分钟进度接近 0，分母过小会放大噪声，给个下限。
    if state == "trading" {
        progress = progress.max(0.01);
    }

    let mut rows = Vec::new();
    for item in POOL {
        let Some(q) = quotes.get(item.code) else {
            continue;
        };
        let (name, price, amount, change_percent, active_net, scale) = q;
        let base = baselines.get(item.code);
        let avg20 = base.as_ref().map(|b| b.avg20);
        rows.push(EtfRow {
            symbol: item.code.to_string(),
            name: name.clone(),
            index_name: item.index_name.to_string(),
            core: item.core,
            price: *price,
            change_percent: *change_percent,
            amount: *amount,
            scale: *scale,
            avg20_amount: avg20,
            ratio: avg20.filter(|a| *a > 0.0).map(|a| amount / (a * progress)),
            active_net: *active_net,
            sparkline: base.map(|b| b.spark.clone()).unwrap_or_default(),
        });
    }

    let core_rows: Vec<&EtfRow> = rows.iter().filter(|r| r.core).collect();
    let amount: f64 = core_rows.iter().map(|r| r.amount).sum();
    // 核心池基准必须全部就绪才算数；缺任何一只就整体置空，宁可显示「数据缺失」也不误导。
    let avg20_total: Option<f64> = core_rows
        .iter()
        .try_fold(0.0, |acc, row| row.avg20_amount.map(|value| acc + value));
    let baseline = avg20_total.map(|sum| sum * progress);
    let ratio = baseline.filter(|b| *b > 0.0).map(|b| amount / b);
    let net = {
        let values: Vec<f64> = core_rows.iter().filter_map(|r| r.active_net).collect();
        (!values.is_empty()).then(|| values.iter().sum())
    };
    let weighted_change = (amount > 0.0).then(|| {
        core_rows
            .iter()
            .map(|r| r.amount * r.change_percent)
            .sum::<f64>()
            / amount
    });

    Ok(EtfBoard {
        date: today,
        time: now.format("%H:%M").to_string(),
        state: state.to_string(),
        progress,
        amount,
        baseline,
        ratio,
        net,
        weighted_change,
        rows,
    })
}

/// 此刻的历史同时点进度；曲线缺失时按交易时段线性估算兜底。
fn progress_at(curve: Option<&CurveEntry>, now: DateTime<FixedOffset>) -> f64 {
    let key = now.format("%H:%M").to_string();
    if let Some(curve) = curve {
        // 午休（11:30–13:00）期间没有新 bar，取「不晚于此刻」的最后一根。
        let mut found = 0.0;
        for (time, fraction) in &curve.points {
            if time.as_str() <= key.as_str() {
                found = *fraction;
            } else {
                break;
            }
        }
        return found.clamp(0.0, 1.0);
    }
    let minutes = now.hour() * 60 + now.minute();
    let elapsed = minutes
        .saturating_sub(OPEN_MINUTES)
        .min(CLOSE_MINUTES - OPEN_MINUTES) as f64;
    (elapsed / (CLOSE_MINUTES - OPEN_MINUTES) as f64).clamp(0.0, 1.0)
}

/// 实时行情：(名称, 现价, 成交额(元), 涨跌幅, 主动净买入(元), 流通市值(亿元))。
type Realtime = (String, f64, f64, f64, Option<f64>, Option<f64>);

async fn fetch_realtime(codes: &[String]) -> Result<HashMap<String, Realtime>, String> {
    let url = format!("{}{}", QUOTE_URL, codes.join(","));
    let bytes = http_client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("腾讯行情请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("腾讯行情返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取腾讯行情失败: {e}"))?;
    let text = decode_gbk(&bytes);
    let mut quotes = HashMap::new();
    for line in text.lines() {
        let Some((head, body)) = line.trim().split_once('=') else {
            continue;
        };
        let Some(code) = head.strip_prefix("v_") else {
            continue;
        };
        let payload = body.trim().trim_end_matches(';').trim().trim_matches('"');
        if payload.is_empty() {
            continue;
        }
        let fields: Vec<&str> = payload.split('~').collect();
        // 字段：1 名称、3 现价、7 外盘(手)、8 内盘(手)、32 涨跌幅、
        // 35「现价/成交量/成交额(元)」、44 流通市值(亿元)。
        let Some(price) = parse_f64(&fields, 3) else {
            continue;
        };
        let amount = fields
            .get(35)
            .and_then(|value| value.split('/').nth(2))
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let outer = parse_f64(&fields, 7).unwrap_or(0.0);
        let inner = parse_f64(&fields, 8).unwrap_or(0.0);
        let active_net = (outer + inner > 0.0).then(|| (outer - inner) / (outer + inner) * amount);
        quotes.insert(
            code.to_string(),
            (
                fields.get(1).copied().unwrap_or("").trim().to_string(),
                price,
                amount,
                parse_f64(&fields, 32).unwrap_or(0.0),
                active_net,
                parse_f64(&fields, 44),
            ),
        );
    }
    if quotes.is_empty() {
        return Err("腾讯行情没有返回任何 ETF 数据".to_string());
    }
    Ok(quotes)
}

/// 取池内所有标的的日线基准；缓存未命中（或跨交易日）的标的并发重建。
async fn baselines(today: &str) -> Result<HashMap<String, BaselineEntry>, String> {
    let cached: HashMap<String, BaselineEntry> = {
        let cache = baseline_cache().lock().map_err(|e| e.to_string())?;
        cache
            .iter()
            .filter(|(_, entry)| entry.date == today)
            .map(|(code, entry)| (code.clone(), entry.clone()))
            .collect()
    };
    let missing: Vec<&PoolItem> = POOL
        .iter()
        .filter(|item| !cached.contains_key(item.code))
        .collect();
    if missing.is_empty() {
        return Ok(cached);
    }

    // 东方财富对并发请求有限流，会间歇返回空响应：并发上限 3 + 每只重试 3 次。
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(3));
    let mut set: JoinSet<(String, Result<BaselineEntry, String>)> = JoinSet::new();
    for item in missing {
        let gate = gate.clone();
        let code = item.code.to_string();
        let date = today.to_string();
        set.spawn(async move {
            let _permit = gate.acquire().await.expect("信号量不关闭");
            (code.clone(), fetch_baseline_retry(&code, &date).await)
        });
    }
    let mut result = cached;
    let mut fresh: HashMap<String, BaselineEntry> = HashMap::new();
    while let Some(joined) = set.join_next().await {
        let Ok((code, outcome)) = joined else {
            continue;
        };
        match outcome {
            Ok(entry) => {
                fresh.insert(code.clone(), entry.clone());
                result.insert(code, entry);
            }
            Err(err) => tracing::warn!("ETF 基准获取失败 {code}: {err}"),
        }
    }
    if !fresh.is_empty() {
        let mut cache = baseline_cache().lock().map_err(|e| e.to_string())?;
        // 跨交易日的旧条目一并清掉，避免缓存无限增长。
        cache.retain(|_, entry| entry.date == today);
        cache.extend(fresh);
    }
    Ok(result)
}

/// 新浪 5 分钟 K 线：返回 (完整时间, 每根成交额元)。
/// JSONP 形如 `var _kline([...]);`，这里只取括号内 JSON 数组。
async fn fetch_sina_bars(code: &str, lmt: u32) -> Result<Vec<(String, f64)>, String> {
    let url = format!("{SINA_KLINE_URL}?symbol={code}&scale=5&ma=no&datalen={lmt}");
    let bytes = http_client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("新浪 K 线请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("新浪 K 线返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取新浪 K 线失败: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let (Some(start), Some(end)) = (text.find('('), text.rfind(')')) else {
        return Err("新浪 K 线不是预期的 JSONP 格式".to_string());
    };
    if start >= end {
        return Err("新浪 K 线 JSONP 内容为空".to_string());
    }
    let json: Value = serde_json::from_str(&text[start + 1..end])
        .map_err(|e| format!("解析新浪 K 线失败: {e}"))?;
    let array = json
        .as_array()
        .ok_or_else(|| "新浪 K 线没有数据".to_string())?;
    let mut rows = Vec::new();
    for row in array {
        let Some(day) = row.get("day").and_then(Value::as_str) else {
            continue;
        };
        let Some(amount) = row
            .get("amount")
            .and_then(Value::as_str)
            .and_then(|v| v.parse::<f64>().ok())
        else {
            continue;
        };
        rows.push((day.to_string(), amount));
    }
    if rows.is_empty() {
        return Err("新浪 K 线没有有效成交金额".to_string());
    }
    Ok(rows)
}

/// 拉取基准，失败带指数退避重试（最多 3 次），抵御接口限流。
async fn fetch_baseline_retry(code: &str, today: &str) -> Result<BaselineEntry, String> {
    let mut last_err = String::new();
    for attempt in 0..3u32 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(400 * u64::from(attempt))).await;
        }
        match fetch_baseline(code, today).await {
            Ok(entry) => return Ok(entry),
            Err(err) => last_err = err,
        }
    }
    Err(last_err)
}

/// 单只标的：今日之前的 20 日均额与近 30 日成交额序列。
async fn fetch_baseline(code: &str, today: &str) -> Result<BaselineEntry, String> {
    // 1500 根 5 分钟线约覆盖 32 个交易日；按日聚合成真实日成交额。
    let rows = fetch_sina_bars(code, 1500).await?;
    let mut by_day: BTreeMap<String, f64> = BTreeMap::new();
    for (stamp, amount) in rows {
        let date = stamp.get(..10).unwrap_or("");
        if date == today || date.is_empty() {
            continue;
        }
        *by_day.entry(date.to_string()).or_default() += amount;
    }
    let history: Vec<f64> = by_day.into_values().collect();
    if history.len() < 20 {
        return Err(format!("{code} 历史成交额不足 20 个交易日"));
    }
    let recent20: Vec<f64> = history.iter().rev().take(20).copied().collect();
    Ok(BaselineEntry {
        date: today.to_string(),
        avg20: recent20.iter().sum::<f64>() / recent20.len() as f64,
        spark: history,
    })
}

/// 同时点进度曲线；每个交易日只构建一次，失败不缓存。
async fn progress_curve(today: &str) -> Option<CurveEntry> {
    {
        let cache = curve_cache().lock().ok()?;
        if let Some(curve) = cache.as_ref() {
            if curve.date == today {
                return Some(curve.clone());
            }
        }
    }
    // 20 个交易日 × 48 根 + 当日最多 48 根；新浪 5 分钟成交额。
    let rows = fetch_sina_bars(CURVE_SYMBOL, 1200).await.ok()?;
    let mut days: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
    for (stamp, amount) in rows {
        let Some((date, time)) = stamp.split_once(' ') else {
            continue;
        };
        if date == today || time.len() < 5 {
            continue;
        }
        days.entry(date.to_string())
            .or_default()
            .push((time[..5].to_string(), amount));
    }
    let mut recent: Vec<&Vec<(String, f64)>> = days.values().collect();
    recent.reverse();
    // 只取最近 20 个完整交易日。
    let recent = &recent[..recent.len().min(20)];
    if recent.is_empty() {
        return None;
    }
    // 每个 bar 时点在历史各日的累计占比。
    let mut sums: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    for day in recent {
        let total: f64 = day.iter().map(|(_, amount)| amount).sum();
        if total <= 0.0 {
            continue;
        }
        let mut running = 0.0;
        for (time, amount) in day.iter() {
            running += amount;
            let entry = sums.entry(time.clone()).or_insert((0.0, 0));
            entry.0 += running / total;
            entry.1 += 1;
        }
    }
    let points: Vec<(String, f64)> = sums
        .into_iter()
        .map(|(time, (sum, count))| (time, (sum / count as f64).clamp(0.0, 1.0)))
        .collect();
    if points.is_empty() {
        return None;
    }
    let entry = CurveEntry {
        date: today.to_string(),
        points,
    };
    if let Ok(mut cache) = curve_cache().lock() {
        *cache = Some(entry.clone());
    }
    Some(entry)
}
