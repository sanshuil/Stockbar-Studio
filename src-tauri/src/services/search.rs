//! 股票搜索：并行聚合新浪 suggest（A/港/美）、腾讯 smartbox（中文/拼音）与 Yahoo Finance（美股/ETF 英文全称），
//! 按精确代码匹配与查询语言智能排序并去重。

use crate::models::{Market, SearchResult};
use crate::services::{decode_gbk, http_client, url_encode};
use serde_json::Value;
use std::collections::HashMap;

/// 新浪 suggest：11=沪深A股，12=指数/B股/ETF，31=港股，41=美股。
const SINA_SUGGEST: &str = "https://suggest3.sinajs.cn/suggest/type=11,12,31,41&key=";
const TENCENT_SMARTBOX: &str = "https://smartbox.gtimg.cn/s3/?q=";
const YAHOO_SEARCH: &str = "https://query1.finance.yahoo.com/v1/finance/search";
const TENCENT_REFERER: &str = "https://gu.qq.com/";
const SINA_REFERER: &str = "https://finance.sina.com.cn";
const MAX_RESULTS: usize = 12;

/// 支持直连实时行情与分时的美股交易所代码（过滤澳股/欧股/加股等不支持的海外市场）。
const US_EXCHANGES: &[&str] = &[
    "NMS", "NYQ", "NGM", "NCM", "ASE", "PCX", "BTS", "NYS", "NAS", "BATS", "ARCA", "NASDAQ", "NYSE",
];

/// 并行查询多路搜索源并合并去重；单源超时或失败不影响其他源返回。
pub async fn search(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let keyword = keyword.trim();
    if keyword.is_empty() {
        return Ok(Vec::new());
    }

    let (sina_res, smartbox_res, yahoo_res) = tokio::join!(
        sina_suggest(keyword),
        smartbox(keyword),
        yahoo_search(keyword),
    );

    let sina = sina_res.unwrap_or_default();
    let tencent = smartbox_res.unwrap_or_default();
    let yahoo = yahoo_res.unwrap_or_default();

    Ok(merge_results(keyword, sina, tencent, yahoo))
}

/// 新浪 suggest：GBK 文本，每条记录形如
/// `名称,类型(11/12/31/41),短码,代码,显示名,...;`。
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
    Ok(parse_sina_suggest(&text))
}

fn parse_sina_suggest(text: &str) -> Vec<SearchResult> {
    // 去掉 `var suggestvalue="` 前缀与尾部 `";`，再按分号拆分每条记录。
    let Some((_, body)) = text.split_once("=\"") else {
        return Vec::new();
    };
    let payload = body
        .trim()
        .trim_end_matches(';')
        .trim_end_matches('"')
        .trim();
    if payload.is_empty() {
        return Vec::new();
    }

    let mut results = Vec::new();
    for record in payload.split(';') {
        let record = record.trim();
        if record.is_empty() {
            continue;
        }
        let fields: Vec<&str> = record.split(',').collect();
        if fields.len() < 4 {
            continue;
        }
        let type_code = fields[1].trim();
        let raw_symbol = fields[3].trim();
        if raw_symbol.is_empty() {
            continue;
        }
        let Some(market) =
            market_from_sina_type(type_code).or_else(|| market_from_symbol(raw_symbol))
        else {
            continue;
        };
        let symbol = normalize_symbol(raw_symbol, &market);
        if !is_valid_normalized_symbol(&symbol, &market) {
            continue;
        }
        let name = fields
            .get(4)
            .filter(|value| !value.trim().is_empty())
            .or_else(|| fields.first())
            .map(|value| value.trim().to_string())
            .unwrap_or_else(|| symbol.clone());
        results.push(SearchResult {
            symbol,
            name,
            market,
        });
        if results.len() >= MAX_RESULTS {
            break;
        }
    }
    results
}

/// 腾讯 smartbox：UTF-8 文本 `v_hint="sh~000001~名称~拼音~类型^...";`，
/// 名称中的 `\uXXXX` 用 JSON 解码。
async fn smartbox(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!("{TENCENT_SMARTBOX}{}&t=all", url_encode(keyword));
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
    Ok(parse_smartbox(&text))
}

fn parse_smartbox(text: &str) -> Vec<SearchResult> {
    let payload = text
        .trim()
        .trim_start_matches("v_hint=\"")
        .trim_end_matches(';')
        .trim_end_matches('"');
    if payload.is_empty() || payload == "N" {
        return Vec::new();
    }
    let mut results = Vec::new();
    for entry in payload.split('^') {
        let cols: Vec<&str> = entry.split('~').collect();
        if cols.len() < 3 {
            continue;
        }
        let Some(market) = market_from_hint(cols[0]) else {
            continue;
        };
        let raw_code = cols[1].trim();
        // 过滤美股粉单 OTC（.ps / .pk / .ob），新浪与 Yahoo 分时往往无报价。
        if market == Market::US && is_otc_suffix(raw_code) {
            continue;
        }
        let symbol = normalize_symbol(raw_code, &market);
        if !is_valid_normalized_symbol(&symbol, &market) {
            continue;
        }
        let raw_name = cols[2].trim();
        let name = serde_json::from_str::<String>(&format!("\"{raw_name}\""))
            .unwrap_or_else(|_| raw_name.to_string());
        results.push(SearchResult {
            symbol,
            name,
            market,
        });
        if results.len() >= MAX_RESULTS {
            break;
        }
    }
    results
}

/// Yahoo Finance 搜索：英文全称、美股 ETF（如 Global X Cybersecurity ETF / BUG）与代码匹配最准。
async fn yahoo_search(keyword: &str) -> Result<Vec<SearchResult>, String> {
    let url = format!(
        "{YAHOO_SEARCH}?q={}&quotesCount={MAX_RESULTS}&newsCount=0",
        url_encode(keyword)
    );
    let bytes = http_client()?
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Yahoo 搜索请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Yahoo 搜索返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取 Yahoo 搜索结果失败: {e}"))?;
    let json: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 Yahoo 搜索结果失败: {e}"))?;
    Ok(parse_yahoo_search(&json))
}

fn parse_yahoo_search(json: &Value) -> Vec<SearchResult> {
    let Some(quotes) = json.get("quotes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for item in quotes {
        let quote_type = item
            .get("quoteType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_uppercase();
        if quote_type != "EQUITY" && quote_type != "ETF" {
            continue;
        }
        let Some(raw_symbol) = item.get("symbol").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if raw_symbol.is_empty() {
            continue;
        }
        let exchange = item
            .get("exchange")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_uppercase();
        let Some((symbol, market)) = map_yahoo_symbol(raw_symbol, &exchange) else {
            continue;
        };
        let name = item
            .get("shortname")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                item.get("longname")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(raw_symbol)
            .to_string();
        results.push(SearchResult {
            symbol,
            name,
            market,
        });
        if results.len() >= MAX_RESULTS {
            break;
        }
    }
    results
}

/// 将 Yahoo 代码映射到本 App 约定（仅保留 A股 / 港股 / 美股主流交易所）。
fn map_yahoo_symbol(raw: &str, exchange: &str) -> Option<(String, Market)> {
    let upper = raw.trim().to_uppercase();
    if let Some(code) = upper.strip_suffix(".SS") {
        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        return (digits.len() == 6).then(|| (format!("sh{digits}"), Market::CN));
    }
    if let Some(code) = upper.strip_suffix(".SZ") {
        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        return (digits.len() == 6).then(|| (format!("sz{digits}"), Market::CN));
    }
    if let Some(code) = upper.strip_suffix(".BJ") {
        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        return (digits.len() == 6).then(|| (format!("bj{digits}"), Market::CN));
    }
    if let Some(code) = upper.strip_suffix(".HK") {
        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        return (!digits.is_empty() && digits.len() <= 5)
            .then(|| (format!("hk{:0>5}", digits), Market::HK));
    }
    // 其他带点后缀（如 .AX / .L / .TO / .DE）属于非中美港市场，直接忽略。
    if upper.contains('.') || upper.starts_with('^') {
        return None;
    }
    if US_EXCHANGES.contains(&exchange) {
        let ticker = upper.to_lowercase();
        let sym = format!("us_{ticker}");
        if is_valid_normalized_symbol(&sym, &Market::US) {
            return Some((sym, Market::US));
        }
    }
    None
}

/// 合并三路搜索结果：按语言确定主次顺序，去重时优选更清晰的名称，并将精确代码匹配置顶。
fn merge_results(
    keyword: &str,
    sina: Vec<SearchResult>,
    smartbox: Vec<SearchResult>,
    yahoo: Vec<SearchResult>,
) -> Vec<SearchResult> {
    let kw_trim = keyword.trim();
    let ascii_query = kw_trim.is_ascii();
    let has_space = kw_trim.contains(' ');

    // 纯英文/数字代码搜索（尤其是带空格的英文全称，如 Global X Cybersecurity ETF）：
    // 优先展示 Yahoo，其次新浪全市场，最后腾讯 smartbox；中文搜索则优先新浪与腾讯。
    let batches: [Vec<SearchResult>; 3] = if ascii_query {
        [yahoo, sina, smartbox]
    } else {
        [sina, smartbox, yahoo]
    };

    let mut ordered: Vec<SearchResult> = Vec::new();
    let mut index_by_symbol: HashMap<String, usize> = HashMap::new();

    for batch in batches {
        for item in batch {
            if let Some(&idx) = index_by_symbol.get(&item.symbol) {
                if should_replace_name(&ordered[idx], &item) {
                    ordered[idx].name = item.name;
                }
            } else {
                index_by_symbol.insert(item.symbol.clone(), ordered.len());
                ordered.push(item);
            }
        }
    }

    // 精确代码命中优先排在最前面（如搜 BUG 时 us_bug 排在步步高之前，搜 600519 时 sh600519 置顶）。
    let kw_lower = kw_trim.to_lowercase();
    let kw_digits: String = kw_lower.chars().filter(|c| c.is_ascii_digit()).collect();
    let is_pure_digits = !kw_digits.is_empty() && kw_digits.len() == kw_lower.len();

    ordered.sort_by_key(|item| {
        let exact_code = is_exact_code_match(item, &kw_lower, is_pure_digits, &kw_digits);
        let exact_name = item.name.to_lowercase() == kw_lower;
        let name_contains = has_space && item.name.to_lowercase().contains(&kw_lower);
        if exact_code {
            0u8
        } else if exact_name {
            1u8
        } else if name_contains {
            2u8
        } else {
            3u8
        }
    });

    ordered.truncate(MAX_RESULTS);
    ordered
}

fn is_exact_code_match(
    item: &SearchResult,
    kw_lower: &str,
    is_pure_digits: bool,
    kw_digits: &str,
) -> bool {
    if item.symbol == kw_lower {
        return true;
    }
    match item.market {
        Market::US => item.symbol.strip_prefix("us_") == Some(kw_lower),
        Market::CN => {
            let code = item
                .symbol
                .strip_prefix("sh")
                .or_else(|| item.symbol.strip_prefix("sz"))
                .or_else(|| item.symbol.strip_prefix("bj"))
                .unwrap_or(&item.symbol);
            code == kw_lower
        }
        Market::HK => {
            let code = item.symbol.strip_prefix("hk").unwrap_or(&item.symbol);
            if code == kw_lower {
                return true;
            }
            if is_pure_digits && kw_digits.len() <= 5 {
                let padded = format!("{:0>5}", kw_digits);
                return code == padded;
            }
            false
        }
    }
}

/// 同一个 symbol 在不同源有不同名称时，择优保留更易读的名字。
fn should_replace_name(current: &SearchResult, candidate: &SearchResult) -> bool {
    let cur = current.name.trim();
    let cand = candidate.name.trim();
    if cand.is_empty() || cand.eq_ignore_ascii_case(&candidate.symbol) {
        return false;
    }
    if cur.is_empty() || cur.eq_ignore_ascii_case(&current.symbol) {
        return true;
    }
    match current.market {
        // A股/港股优先保留中文简称（避免 Yahoo 返回全英文如 TENCENT）
        Market::CN | Market::HK => !has_cjk(cur) && has_cjk(cand),
        // 美股：如果当前名字只是 ticker（如 "BUG"），替换为完整名称（如 "Global X Cybersecurity ETF"）
        Market::US => {
            let ticker = current
                .symbol
                .strip_prefix("us_")
                .unwrap_or(&current.symbol);
            cur.eq_ignore_ascii_case(ticker) && !cand.eq_ignore_ascii_case(ticker)
        }
    }
}

fn has_cjk(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
}

fn market_from_sina_type(type_code: &str) -> Option<Market> {
    match type_code.trim() {
        "11" | "12" => Some(Market::CN),
        "31" => Some(Market::HK),
        "41" => Some(Market::US),
        _ => None,
    }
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
        Market::CN => {
            if value.starts_with("sh") || value.starts_with("sz") || value.starts_with("bj") {
                value
            } else if value.starts_with('6') {
                format!("sh{value}")
            } else if value.starts_with('4') || value.starts_with('8') {
                format!("bj{value}")
            } else {
                format!("sz{value}")
            }
        }
        Market::HK => {
            let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
            format!("hk{:0>5}", digits)
        }
        Market::US => {
            let raw = value
                .trim_start_matches("us_")
                .trim_start_matches("gb_")
                .trim_start_matches("us.");
            // 去掉腾讯搜索返回的交易所后缀（如 tsla.oq / baba.n / spy.am）
            let ticker = strip_us_exchange_suffix(raw);
            format!("us_{ticker}")
        }
    }
}

fn is_valid_normalized_symbol(symbol: &str, market: &Market) -> bool {
    match market {
        Market::CN => {
            symbol.len() == 8
                && (symbol.starts_with("sh")
                    || symbol.starts_with("sz")
                    || symbol.starts_with("bj"))
                && symbol[2..].chars().all(|c| c.is_ascii_digit())
        }
        Market::HK => {
            symbol.len() == 7
                && symbol.starts_with("hk")
                && symbol[2..].chars().all(|c| c.is_ascii_digit())
        }
        Market::US => {
            let Some(ticker) = symbol.strip_prefix("us_") else {
                return false;
            };
            !ticker.is_empty()
                && ticker.len() <= 10
                && ticker
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        }
    }
}

fn is_otc_suffix(raw: &str) -> bool {
    let lower = raw.trim().to_lowercase();
    lower.ends_with(".ps") || lower.ends_with(".pk") || lower.ends_with(".ob")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sina_cn_hk_us() {
        let raw = r#"var suggestvalue="步步高,11,002251,sz002251,步步高,,步步高,99,1,,,;BUG,41,bug,bug,Global X Cyber Security ETF,,Global X Cyber Security ETF,99,1,,,,;特步国际,31,01368,01368,特步国际,,特步国际,99,1,,,,";"#;
        let list = parse_sina_suggest(raw);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].symbol, "sz002251");
        assert_eq!(list[0].market, Market::CN);
        assert_eq!(list[1].symbol, "us_bug");
        assert_eq!(list[1].market, Market::US);
        assert_eq!(list[1].name, "Global X Cyber Security ETF");
        assert_eq!(list[2].symbol, "hk01368");
        assert_eq!(list[2].market, Market::HK);
    }

    #[test]
    fn parses_yahoo_etf_and_filters_non_us_exchanges() {
        let sample = serde_json::json!({
            "quotes": [
                { "exchange": "NGM", "shortname": "Global X Cybersecurity ETF", "quoteType": "ETF", "symbol": "BUG" },
                { "exchange": "ASX", "shortname": "GBLXBUGG ETF UNITS", "quoteType": "ETF", "symbol": "BUGG.AX" },
                { "exchange": "NYS", "shortname": "NYSE Arca Gold BUGS Index", "quoteType": "INDEX", "symbol": "^HUI" },
                { "exchange": "HKG", "shortname": "TENCENT", "quoteType": "EQUITY", "symbol": "0700.HK" }
            ]
        });
        let list = parse_yahoo_search(&sample);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].symbol, "us_bug");
        assert_eq!(list[0].market, Market::US);
        assert_eq!(list[1].symbol, "hk00700");
        assert_eq!(list[1].market, Market::HK);
    }

    #[test]
    fn merges_and_ranks_exact_ticker_first() {
        let sina = vec![
            SearchResult {
                symbol: "sz002251".into(),
                name: "步步高".into(),
                market: Market::CN,
            },
            SearchResult {
                symbol: "us_bug".into(),
                name: "Global X Cyber Security ETF".into(),
                market: Market::US,
            },
        ];
        let yahoo = vec![SearchResult {
            symbol: "us_bug".into(),
            name: "Global X Cybersecurity ETF".into(),
            market: Market::US,
        }];
        let smart = vec![SearchResult {
            symbol: "us_bug".into(),
            name: "网络安全etfglobalx".into(),
            market: Market::US,
        }];
        let merged = merge_results("BUG", sina, smart, yahoo);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].symbol, "us_bug");
        assert_eq!(merged[0].name, "Global X Cybersecurity ETF");
        assert_eq!(merged[1].symbol, "sz002251");
    }

    #[test]
    fn normalizes_us_ticker_starting_with_us() {
        // 如 USB（美国合众银行）不能被错误剥掉 "us" 前缀
        assert_eq!(normalize_symbol("usb.n", &Market::US), "us_usb");
        assert_eq!(normalize_symbol("us_aapl", &Market::US), "us_aapl");
    }
}
