//! 股票搜索：腾讯 fuzzy 为主，新浪 suggest 兜底，腾讯 smartbox 补充港股/美股。

use crate::models::{Market, SearchResult};
use crate::services::{decode_gbk, http_client, url_encode};
use serde_json::Value;

const TENCENT_FUZZY: &str = "https://proxy.finance.qq.com/cgi/cgi-bin/search/fuzzy";
const SINA_SUGGEST: &str = "https://suggest3.sinajs.cn/suggest/type=11,12&key=";
const TENCENT_SMARTBOX: &str = "https://smartbox.gtimg.cn/s3/?q=";
const TENCENT_REFERER: &str = "https://gu.qq.com/";
const SINA_REFERER: &str = "https://finance.sina.com.cn";
const MAX_RESULTS: usize = 10;

/// 按优先级依次尝试各搜索源，任一返回有效结果即止。
pub async fn search(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let keyword = keyword.trim();
    if keyword.is_empty() {
        return Ok(Vec::new());
    }
    if let Ok(results) = tencent_fuzzy(keyword).await {
        if !results.is_empty() {
            return Ok(results);
        }
    }
    if let Ok(results) = sina_suggest(keyword).await {
        if !results.is_empty() {
            return Ok(results);
        }
    }
    smartbox(keyword).await
}

/// 腾讯财经模糊搜索：JSON，兼容 data.items / data 数组两种结构。
async fn tencent_fuzzy(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!(
        "{TENCENT_FUZZY}?key={}&limit={MAX_RESULTS}",
        url_encode(keyword)
    );
    let bytes = http_client()?
        .get(url)
        .header("Referer", TENCENT_REFERER)
        .send()
        .await
        .map_err(|e| format!("腾讯搜索请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("腾讯搜索返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取腾讯搜索结果失败: {e}"))?;
    let json: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析腾讯搜索结果失败: {e}"))?;
    let Some(items) = json
        .pointer("/data/items")
        .or_else(|| json.pointer("/data"))
        .and_then(Value::as_array)
    else {
        return Ok(Vec::new());
    };

    let mut results = Vec::new();
    for item in items {
        let Some(symbol) = text_field(item, &["symbol", "code", "scode"]) else {
            continue;
        };
        let Some(name) = text_field(item, &["name", "shortName", "short_name"]) else {
            continue;
        };
        let market = text_field(item, &["market", "type"])
            .and_then(|value| market_from_hint(&value))
            .or_else(|| market_from_symbol(&symbol))
            .unwrap_or(Market::CN);
        results.push(SearchResult {
            symbol: normalize_symbol(&symbol, &market),
            name,
            market,
        });
        if results.len() >= MAX_RESULTS {
            break;
        }
    }
    Ok(results)
}

/// 新浪 suggest：GBK 文本，每条记录形如
/// `var suggestvalue="名称,11,600519,sh600519,名称,,名称,99,1,,,,";`。
async fn sina_suggest(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!("{SINA_SUGGEST}{}", url_encode(keyword));
    let bytes = http_client()?
        .get(url)
        .header("Referer", SINA_REFERER)
        .send()
        .await
        .map_err(|e| format!("新浪搜索请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("新浪搜索返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取新浪搜索结果失败: {e}"))?;
    let text = decode_gbk(&bytes);
    let mut results = Vec::new();
    for record in text.split(';') {
        let Some((_, body)) = record.split_once("=\"") else {
            continue;
        };
        let payload = body.trim_end_matches('"').trim();
        if payload.is_empty() {
            continue;
        }
        let fields: Vec<&str> = payload.split(',').collect();
        if fields.len() < 4 {
            continue;
        }
        let symbol = fields[3].trim();
        if symbol.is_empty() {
            continue;
        }
        let Some(market) = market_from_symbol(symbol) else {
            continue;
        };
        let name = fields
            .get(4)
            .filter(|value| !value.trim().is_empty())
            .or_else(|| fields.get(0))
            .map(|value| value.trim().to_string())
            .unwrap_or_else(|| symbol.to_string());
        results.push(SearchResult {
            symbol: normalize_symbol(symbol, &market),
            name,
            market,
        });
        if results.len() >= MAX_RESULTS {
            break;
        }
    }
    Ok(results)
}

/// 腾讯 smartbox：GBK/UTF-8 混合的 `v_hint="sh~000001~名称~拼音~类型^...";`，
/// 名称中的 `\uXXXX` 用 JSON 解码。
async fn smartbox(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!(
        "{TENCENT_SMARTBOX}{}&t=all",
        url_encode(keyword)
    );
    let bytes = http_client()?
        .get(url)
        .header("Referer", TENCENT_REFERER)
        .send()
        .await
        .map_err(|e| format!("腾讯 smartbox 搜索失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("腾讯 smartbox 返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取腾讯 smartbox 结果失败: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let payload = text
        .trim()
        .trim_start_matches("v_hint=\"")
        .trim_end_matches(';')
        .trim_end_matches('"');
    let mut results = Vec::new();
    for entry in payload.split('^') {
        let cols: Vec<&str> = entry.split('~').collect();
        if cols.len() < 3 {
            continue;
        }
        let Some(market) = market_from_hint(cols[0]) else {
            continue;
        };
        let raw_name = cols[2];
        let name = serde_json::from_str::<String>(&format!("\"{raw_name}\""))
            .unwrap_or_else(|_| raw_name.to_string());
        results.push(SearchResult {
            symbol: normalize_symbol(cols[1], &market),
            name,
            market,
        });
        if results.len() >= MAX_RESULTS {
            break;
        }
    }
    Ok(results)
}

fn text_field(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// 从市场标识或类型（如 `GP_HK`、`us`、`sh`）判断市场。
fn market_from_hint(hint: &str) -> Option<Market> {
    let value = hint.trim().to_lowercase();
    if value.starts_with("hk") || value.contains("_hk") {
        Some(Market::HK)
    } else if value.starts_with("us") || value.contains("_us") || value.starts_with("gb") {
        Some(Market::US)
    } else if value.starts_with("sh")
        || value.starts_with("sz")
        || value.starts_with("bj")
        || value.contains("_a")
    {
        Some(Market::CN)
    } else {
        None
    }
}

fn market_from_symbol(symbol: &str) -> Option<Market> {
    let value = symbol.trim().to_lowercase();
    market_from_hint(&value)
}

/// 统一为本 App 的代码约定：A股保留 sh/sz/bj，港股 hk + 5 位，美股 us_ + ticker。
fn normalize_symbol(symbol: &str, market: &Market) -> String {
    let value = symbol.trim().to_lowercase();
    match market {
        Market::CN => value,
        Market::HK => {
            let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
            format!("hk{:0>5}", digits)
        }
        Market::US => {
            let raw = value
                .trim_start_matches("us_")
                .trim_start_matches("gb_")
                .trim_start_matches("us");
            // 去掉腾讯搜索返回的交易所后缀（如 tsla.oq / baba.n / spy.am）
            let ticker = strip_us_exchange_suffix(raw);
            format!("us_{ticker}")
        }
    }
}

fn strip_us_exchange_suffix(ticker: &str) -> &str {
    for suffix in [".oq", ".n", ".am", ".a", ".o", ".k", ".p", ".us"] {
        if let Some(base) = ticker.strip_suffix(suffix) {
            if !base.is_empty() {
                return base;
            }
        }
    }
    ticker
}
