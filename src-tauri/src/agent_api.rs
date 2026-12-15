//! 本地 HTTP API —— 供 AI agent（Claude Code / Alma 等）通过 curl 调用。
//! 仅监听 127.0.0.1 回环，不对外暴露。实现极简 HTTP/1.1 GET 解析，无额外依赖。

use serde_json::json;
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::commands;
use crate::models::ChartPoint;
use crate::state::AppState;

/// 本地 API 监听端口。
const API_PORT: u16 = 8371;

/// 启动本地 HTTP server（在 tauri async runtime 里 spawn）。
pub fn spawn_agent_api(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let addr = format!("127.0.0.1:{}", API_PORT);
        let listener = match TcpListener::bind(&addr).await {
            Ok(l) => {
                tracing::info!("Agent API 已启动: http://{}", addr);
                l
            }
            Err(e) => {
                tracing::warn!("Agent API 端口 {} 绑定失败: {}", API_PORT, e);
                return;
            }
        };
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = handle_client(stream, app).await {
                            tracing::debug!("Agent API 请求处理失败: {}", e);
                        }
                    });
                }
                Err(e) => tracing::warn!("Agent API accept 失败: {}", e),
            }
        }
    });
}

async fn handle_client(mut stream: TcpStream, app: AppHandle) -> std::io::Result<()> {
    // 读取请求头 + 按 Content-Length 读取 body（上限 1MB，防异常请求）。
    let mut buf = vec![0u8; 8192];
    let mut total = stream.read(&mut buf).await?;
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf[..total]) {
            break pos;
        }
        if total >= buf.len() {
            buf.resize(total * 2, 0);
        }
        if total >= 1_048_576 {
            return write_json(&mut stream, 431, &json!({"error": "请求头过大"})).await;
        }
        let n = stream.read(&mut buf[total..]).await?;
        if n == 0 {
            break total;
        }
        total += n;
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let first_line = head.lines().next().unwrap_or("").trim();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };

    // 按 Content-Length 继续读 body
    let content_length = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let mut body_bytes = buf[header_end + 4..total].to_vec();
    while body_bytes.len() < content_length {
        let mut chunk = vec![0u8; 8192];
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body_bytes.extend_from_slice(&chunk[..n]);
        if body_bytes.len() > 1_048_576 {
            return write_json(&mut stream, 413, &json!({"error": "请求体过大"})).await;
        }
    }
    let body: serde_json::Value = if body_bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&body_bytes).unwrap_or(serde_json::Value::Null)
    };

    let state = app.state::<AppState>();
    // MCP 端点：JSON-RPC 2.0（Streamable HTTP，无状态），供 magpie 等 MCP 客户端接入
    if path == "/mcp" {
        let msg = if body.is_object() {
            body.clone()
        } else {
            json!({})
        };
        let (status, resp) = handle_mcp(&msg, &app).await;
        return write_json(&mut stream, status, &resp).await;
    }
    let (status, resp) = match method {
        "GET" => route_get(path, query, &state).await,
        "POST" => route_post(path, &body, &app).await,
        _ => (405, json!({"error": "仅支持 GET / POST"})),
    };
    write_json(&mut stream, status, &resp).await
}

/// 找到 \r\n\r\n 的位置（请求头结束）。
fn find_header_end(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|w| w == b"\r\n\r\n")
}

/// POST 写操作：修改持仓 / 增删自选股。成功后广播事件让前端即时刷新。
async fn route_post(
    path: &str,
    body: &serde_json::Value,
    app: &AppHandle,
) -> (u16, serde_json::Value) {
    let state = app.state::<AppState>();
    let err = |msg: String| (400, json!({"error": msg}));

    match path {
        // 修改持仓：{symbol, cost, shares}
        "/api/position" => {
            let symbol = body
                .get("symbol")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let cost = body.get("cost").and_then(|v| v.as_f64());
            let shares = body.get("shares").and_then(|v| v.as_f64());
            match (symbol, cost, shares) {
                (Some(symbol), Some(cost), Some(shares)) => {
                    if cost < 0.0 || shares < 0.0 {
                        return err("cost / shares 不能为负".into());
                    }
                    match state.update_stock(&symbol, cost, shares) {
                        Ok(()) => {
                            notify_portfolio_changed(app);
                            (
                                200,
                                json!({"ok": true, "symbol": symbol, "cost": cost, "shares": shares}),
                            )
                        }
                        Err(e) => (404, json!({"error": e})),
                    }
                }
                _ => err("需要 symbol / cost / shares 字段".into()),
            }
        }
        // 添加自选股：{symbol, name, market, cost?, shares?}
        "/api/stocks" => {
            let symbol = body
                .get("symbol")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let name = body
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let market = body
                .get("market")
                .and_then(|v| v.as_str())
                .and_then(|s| serde_json::from_value::<crate::models::Market>(json!(s)).ok());
            match (symbol, name, market) {
                (Some(symbol), Some(name), Some(market)) => {
                    let cost = body.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let shares = body.get("shares").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let stock = crate::models::Stock {
                        id: symbol.clone(),
                        symbol,
                        name,
                        market,
                        cost,
                        shares,
                    };
                    match state.add_stock(stock) {
                        Ok(()) => {
                            notify_portfolio_changed(app);
                            (200, json!({"ok": true, "added": body["symbol"]}))
                        }
                        Err(e) => (409, json!({"error": e})),
                    }
                }
                _ => err("需要 symbol / name / market（cn|hk|us）字段".into()),
            }
        }
        // 删除自选股：{symbol}
        "/api/stocks/remove" => {
            let symbol = body
                .get("symbol")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            match symbol {
                Some(symbol) => match state.remove_stock(&symbol) {
                    Ok(()) => {
                        notify_portfolio_changed(app);
                        (200, json!({"ok": true, "removed": symbol}))
                    }
                    Err(e) => (404, json!({"error": e})),
                },
                None => err("需要 symbol 字段".into()),
            }
        }
        _ => (
            404,
            json!({"error": "未找到端点", "hint": "POST /api/position, /api/stocks, /api/stocks/remove"}),
        ),
    }
}

/// 持仓变更后广播事件，前端收到后重新拉取列表并刷新界面。
fn notify_portfolio_changed(app: &AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("portfolio-changed", ());
}

async fn route_get(path: &str, query: Option<&str>, state: &AppState) -> (u16, serde_json::Value) {
    match path {
        "/health" => (200, json!({"ok": true, "service": "stockbar-studio"})),
        "/api/session" | "/api/sessions" => (200, json!(crate::services::session::now_sessions())),
        "/api/stocks" => {
            let stocks = state.list_stocks();
            (200, json!({"count": stocks.len(), "stocks": stocks}))
        }
        "/api/quotes" => {
            let stocks = state.list_stocks();
            match commands::fetch_quotes(stocks.clone()).await {
                Ok(quotes) => (200, json!({"count": quotes.len(), "quotes": quotes})),
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/portfolio" => {
            let stocks = state.list_stocks();
            match commands::fetch_quotes(stocks.clone()).await {
                Ok(quotes) => {
                    // 先刷新汇率再汇总，保证 API 单独调用时也是人民币口径
                    let rates = commands::fetch_rates_cached().await.unwrap_or(
                        crate::models::ExchangeRates {
                            usd_cny: 6.68,
                            hkd_cny: 0.853,
                            updated_at: String::new(),
                        },
                    );
                    let summary = commands::summarize(&quotes, &stocks, &rates);
                    (200, json!(summary))
                }
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/etf" => match crate::services::etf::fetch_board().await {
            Ok(board) => (200, json!(board)),
            Err(e) => (502, json!({"error": e})),
        },
        "/api/rates" => match crate::commands::fetch_rates_cached().await {
            Ok(rates) => (200, json!(rates)),
            Err(e) => (502, json!({"error": e})),
        },
        "/api/stock/detail" | "/api/stock" => {
            let symbol = query_param(query, "symbol")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if symbol.is_empty() {
                return (
                    400,
                    json!({"error": "缺少 symbol 参数，如 ?symbol=us_aapl 或 ?symbol=hk00700&market=hk"}),
                );
            }
            let market_param = query_param(query, "market");
            match stock_detail(&symbol, market_param.as_deref(), state).await {
                Ok(detail) => (200, detail),
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/chart" => {
            let symbol = query_param(query, "symbol")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if symbol.is_empty() {
                return (
                    400,
                    json!({"error": "缺少 symbol 参数，如 ?symbol=us_aapl"}),
                );
            }
            // 市场优先级：显式参数 > 自选列表 > 代码前缀推断
            let explicit = match query_param(query, "market")
                .as_deref()
                .map(crate::models::Market::deserialize_market)
                .transpose()
            {
                Ok(m) => m,
                Err(e) => return (400, json!({"error": e})),
            };
            let market = explicit
                .or_else(|| {
                    state
                        .list_stocks()
                        .iter()
                        .find(|s| s.symbol == symbol)
                        .map(|s| s.market)
                })
                .unwrap_or_else(|| infer_market(&symbol));
            let m = market_str(market);
            match commands::fetch_chart(symbol.clone(), market).await {
                Ok(points) => {
                    let pts: Vec<ChartPoint> = points;
                    (
                        200,
                        json!({"symbol": symbol, "market": m, "count": pts.len(), "points": pts}),
                    )
                }
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/kline" => {
            let symbol = query_param(query, "symbol")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if symbol.is_empty() {
                return (
                    400,
                    json!({"error": "缺少 symbol 参数，如 ?symbol=us_aapl&period=day"}),
                );
            }
            let explicit = match query_param(query, "market")
                .as_deref()
                .map(crate::models::Market::deserialize_market)
                .transpose()
            {
                Ok(m) => m,
                Err(e) => return (400, json!({"error": e})),
            };
            let market = explicit
                .or_else(|| {
                    state
                        .list_stocks()
                        .iter()
                        .find(|s| s.symbol == symbol)
                        .map(|s| s.market)
                })
                .unwrap_or_else(|| infer_market(&symbol));
            let period = query_param(query, "period");
            if let Some(Err(e)) = period.as_deref().map(crate::models::KlinePeriod::parse) {
                return (400, json!({"error": e}));
            }
            match commands::fetch_kline(symbol, market, period).await {
                Ok(series) => (200, json!(series)),
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/search" => {
            let kw = query_param(query, "q")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if kw.is_empty() {
                return (400, json!({"error": "缺少 q 参数，如 ?q=苹果"}));
            }
            match commands::search_stocks(kw).await {
                Ok(results) => (200, json!({"count": results.len(), "results": results})),
                Err(e) => (502, json!({"error": e})),
            }
        }
        _ => (
            404,
            json!({"error": "未找到端点", "hint": "GET /health, /api/session, /api/stocks, /api/quotes, /api/portfolio, /api/rates, /api/etf, /api/stock/detail?symbol=, /api/chart?symbol=, /api/kline?symbol=&period=, /api/search?q="}),
        ),
    }
}

/// 个股详情：实时行情 + 持仓盈亏 + 分时统计。symbol 可来自自选，也可直接查询。
async fn stock_detail(
    symbol: &str,
    market: Option<&str>,
    state: &AppState,
) -> Result<serde_json::Value, String> {
    let stocks = state.list_stocks();
    let known = stocks.iter().find(|s| s.symbol == symbol);

    // 市场优先级：显式参数 > 自选列表 > 前缀推断。
    let market = market
        .map(crate::models::Market::deserialize_market)
        .transpose()?
        .or_else(|| known.map(|s| s.market))
        .unwrap_or_else(|| infer_market(symbol));
    let name = known
        .map(|s| s.name.clone())
        .unwrap_or_else(|| symbol.to_string());
    let cost = known.map(|s| s.cost).unwrap_or(0.0);
    let shares = known.map(|s| s.shares).unwrap_or(0.0);

    // 临时 Stock 只用来走行情管线；不写回自选列表。
    let stock = crate::models::Stock {
        id: symbol.to_string(),
        name: name.clone(),
        market,
        symbol: symbol.to_string(),
        cost,
        shares,
    };

    let (quote_result, chart_result) = tokio::join!(
        commands::fetch_quotes(vec![stock]),
        commands::fetch_chart(symbol.to_string(), market)
    );
    let quote = quote_result?
        .into_iter()
        .find(|q| q.symbol == symbol)
        .ok_or_else(|| format!("未取到 {symbol} 的行情"))?;
    let rates = commands::fetch_rates_cached()
        .await
        .unwrap_or(crate::models::ExchangeRates {
            usd_cny: 6.68,
            hkd_cny: 0.853,
            updated_at: String::new(),
        });
    let rate = match market {
        crate::models::Market::CN => 1.0,
        crate::models::Market::HK => rates.hkd_cny,
        crate::models::Market::US => rates.usd_cny,
    };

    // 昨收按常规盘涨跌幅反推（盘外涨跌对应的是盘外价，不是常规收盘价）。
    let prev_close = if quote.change_percent > -100.0 {
        Some(quote.price / (1.0 + quote.change_percent / 100.0))
    } else {
        None
    };

    // 分时统计：真实分时可用时才有意义；否则置空，避免 agent 拿到演示数据。
    let chart_stats = chart_result
        .as_deref()
        .ok()
        .and_then(|pts| chart_stats_json(pts, prev_close));
    let chart = chart_result
        .as_deref()
        .ok()
        .map(|pts| json!({"count": pts.len(), "points": pts}));

    let has_position = cost > 0.0 && shares > 0.0;
    let market_value_local = quote.price * shares;
    // 日盈亏保留涨跌符号：昨收 = 现价 / (1 + 涨跌幅)，当日变动 = 现价 - 昨收
    let day_pnl_local =
        quote.price * quote.change_percent / (100.0 + quote.change_percent) * shares;
    let float_pnl_local = (quote.price - cost) * shares;
    let position = json!({
        "has_position": has_position,
        "cost": cost,
        "shares": shares,
        "market_value_local": market_value_local,
        "market_value_cny": market_value_local * rate,
        "day_pnl_cny": day_pnl_local * rate,
        "float_pnl_cny": float_pnl_local * rate,
        "rate_to_cny": rate,
    });

    Ok(json!({
        "symbol": quote.symbol,
        "name": name,
        "market": market_str(market),
        "quote": {
            "price": quote.price,
            "change_percent": quote.change_percent,
            "prev_close": prev_close,
            "session": quote.session,
            "session_price": quote.session_price,
            "session_change": quote.session_change,
            "updated_at": quote.updated_at,
        },
        "position": position,
        "chart": chart,
        "chart_stats": chart_stats,
    }))
}

/// 从 query 市场字符串解析 Market。
impl crate::models::Market {
    fn deserialize_market(value: &str) -> Result<Self, String> {
        match value.trim().to_lowercase().as_str() {
            "cn" => Ok(Self::CN),
            "hk" => Ok(Self::HK),
            "us" => Ok(Self::US),
            _ => Err(format!("market 仅支持 cn / hk / us，收到 {value}")),
        }
    }
}

/// 按 symbol 前缀与位数粗略推断市场：sh/sz/bj → CN，hk → HK，6 位数字 → CN，
/// 5 位及以下纯数字 → HK，其余字母代码 → US。
fn infer_market(symbol: &str) -> crate::models::Market {
    let s = symbol.trim().to_lowercase();
    if s.starts_with("sh") || s.starts_with("sz") || s.starts_with("bj") {
        return crate::models::Market::CN;
    }
    if s.starts_with("hk") || s.starts_with("r_hk") {
        return crate::models::Market::HK;
    }
    if s.starts_with("us_") || s.starts_with("gb_") {
        return crate::models::Market::US;
    }
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
    if digits >= 6 {
        crate::models::Market::CN
    } else if digits > 0 && digits <= 5 {
        crate::models::Market::HK
    } else {
        crate::models::Market::US
    }
}

/// 从分时点提炼 open / high / low / close / avg / amplitude，供 agent 直接读结论。
fn chart_stats_json(points: &[ChartPoint], prev_close: Option<f64>) -> Option<serde_json::Value> {
    if points.is_empty() {
        return None;
    }
    let open = points.first()?.price;
    let close = points.last()?.price;
    let high = points.iter().map(|p| p.price).fold(f64::MIN, f64::max);
    let low = points.iter().map(|p| p.price).fold(f64::MAX, f64::min);
    let avg = points.last()?.avg_price;
    let amplitude = prev_close
        .filter(|p| *p > 0.0)
        .map(|p| (high - low) / p * 100.0);
    Some(json!({
        "open": open,
        "high": high,
        "low": low,
        "close": close,
        "avg": avg,
        "amplitude": amplitude,
        "count": points.len(),
        "time_range": format!("{} – {}", points.first()?.time, points.last()?.time),
    }))
}

/// 从 query string 取参数值并做标准 URL 解码（支持 UTF-8 `%XX` 与 `+` 转空格）。
fn query_param(query: Option<&str>, key: &str) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn market_str(m: crate::models::Market) -> &'static str {
    match m {
        crate::models::Market::CN => "cn",
        crate::models::Market::HK => "hk",
        crate::models::Market::US => "us",
    }
}

async fn write_json(
    stream: &mut TcpStream,
    status: u16,
    body: &serde_json::Value,
) -> std::io::Result<()> {
    let payload = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        _ => "Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        status, reason, payload.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&payload).await?;
    stream.flush().await
}

// ============================================================
// MCP (JSON-RPC 2.0 Streamable HTTP) —— 供 magpie / Alma 等 MCP 客户端接入
// ============================================================

/// MCP 工具定义（供 tools/list 返回）。
const MCP_TOOLS: &[(&str, &str, &str)] = &[
    (
        "get_quotes",
        "获取所有自选股的实时行情（价格、涨跌幅、盘前盘后、更新时间）",
        r#"{"type":"object","properties":{},"required":[]}"#,
    ),
    (
        "get_portfolio",
        "获取持仓汇总：今日盈亏、浮动盈亏、持仓市值（已按汇率换算成人民币）",
        r#"{"type":"object","properties":{},"required":[]}"#,
    ),
    (
        "get_stocks",
        "获取自选股列表（含成本价、股数、市场）",
        r#"{"type":"object","properties":{},"required":[]}"#,
    ),
    (
        "get_rates",
        "获取实时汇率（USD/CNY、HKD/CNY）",
        r#"{"type":"object","properties":{},"required":[]}"#,
    ),
    (
        "get_market_sessions",
        "获取 A股 / 港股 / 美股当前交易时段、是否开市与下一次常规盘开盘时间（GET /api/session 同源）",
        r#"{"type":"object","properties":{},"required":[]}"#,
    ),
    (
        "get_etf_board",
        "获取宽基 ETF 看板（核心池成交额、同时点放量倍数、主动净买入，用于判断国家队动向）",
        r#"{"type":"object","properties":{},"required":[]}"#,
    ),
    (
        "get_stock_detail",
        "获取单只股票的完整详情：实时行情、昨收、盘外时段、持仓盈亏、分时统计。未自选的代码也可查询",
        r#"{"type":"object","properties":{"symbol":{"type":"string","description":"股票代码，如 us_aapl、sh513130、hk03690"},"market":{"type":"string","enum":["cn","hk","us"],"description":"市场；不传则按自选列表或代码前缀推断"}},"required":["symbol"]}"#,
    ),
    (
        "get_chart",
        "获取个股当日分时数据（含均价线）。美股覆盖盘前盘中盘后夜盘",
        r#"{"type":"object","properties":{"symbol":{"type":"string","description":"股票代码，如 us_aapl、sh513130、hk03690"}},"required":["symbol"]}"#,
    ),
    (
        "get_kline",
        "获取个股 K 线（蜡烛）数据，含开高低收与成交量。period 可选 day/week/month/m1/m5/m15",
        r#"{"type":"object","properties":{"symbol":{"type":"string","description":"股票代码，如 us_aapl、sh600519、hk00700"},"period":{"type":"string","enum":["day","week","month","m1","m5","m15"],"description":"K 线周期，默认 day"}},"required":["symbol"]}"#,
    ),
    (
        "search_stocks",
        "搜索股票（名称或代码），返回可添加的代码与市场",
        r#"{"type":"object","properties":{"q":{"type":"string","description":"搜索关键词，如 苹果、AAPL、600000"}},"required":["q"]}"#,
    ),
    (
        "update_position",
        "修改持仓的成本价与股数。设 cost=0, shares=0 可清除持仓",
        r#"{"type":"object","properties":{"symbol":{"type":"string","description":"股票代码"},"cost":{"type":"number","description":"成本价"},"shares":{"type":"number","description":"持仓股数"}},"required":["symbol","cost","shares"]}"#,
    ),
    (
        "add_stock",
        "添加自选股，可同时设置持仓",
        r#"{"type":"object","properties":{"symbol":{"type":"string","description":"股票代码"},"name":{"type":"string","description":"股票名称"},"market":{"type":"string","enum":["cn","hk","us"],"description":"市场"},"cost":{"type":"number","description":"成本价，默认0"},"shares":{"type":"number","description":"股数，默认0"}},"required":["symbol","name","market"]}"#,
    ),
    (
        "remove_stock",
        "删除自选股",
        r#"{"type":"object","properties":{"symbol":{"type":"string","description":"股票代码"}},"required":["symbol"]}"#,
    ),
];

/// 处理一条 MCP JSON-RPC 消息，返回 (HTTP 状态, JSON-RPC 响应)。
async fn handle_mcp(msg: &serde_json::Value, app: &AppHandle) -> (u16, serde_json::Value) {
    let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(json!({}));

    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2025-03-26",
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "stockbar-studio", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Stockbar Studio 行情 MCP：读取 A股/港股/美股实时行情、持仓盈亏、汇率、宽基 ETF 看板、个股详情与分时数据，也可修改持仓与自选股。"
        }),
        "ping" | "notifications/initialized" => {
            if id.is_null() {
                return (202, json!({})); // 通知类无需响应
            }
            json!({})
        }
        "tools/list" => {
            let tools: Vec<serde_json::Value> = MCP_TOOLS
                .iter()
                .map(|(name, desc, schema)| {
                    json!({
                        "name": name,
                        "description": desc,
                        "inputSchema": serde_json::from_str::<serde_json::Value>(schema).unwrap_or(json!({"type":"object"}))
                    })
                })
                .collect();
            json!({ "tools": tools })
        }
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (is_error, text) = call_tool(name, &args, app).await;
            json!({
                "content": [{ "type": "text", "text": text }],
                "isError": is_error
            })
        }
        "resources/list" => json!({ "resources": [] }),
        "prompts/list" => json!({ "prompts": [] }),
        _ => {
            return (
                404,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("未知方法: {}", method) }
                }),
            )
        }
    };

    (200, json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// 执行 MCP 工具调用，返回 (是否错误, 文本结果)。
async fn call_tool(name: &str, args: &serde_json::Value, app: &AppHandle) -> (bool, String) {
    let state = app.state::<AppState>();
    let stocks = state.list_stocks();
    let result: Result<serde_json::Value, String> = match name {
        "get_quotes" => commands::fetch_quotes(stocks.clone())
            .await
            .map(|q| json!({ "count": q.len(), "quotes": q })),
        "get_portfolio" => match commands::fetch_quotes(stocks.clone()).await {
            Ok(q) => {
                let rates =
                    commands::fetch_rates_cached()
                        .await
                        .unwrap_or(crate::models::ExchangeRates {
                            usd_cny: 6.68,
                            hkd_cny: 0.853,
                            updated_at: String::new(),
                        });
                Ok(json!(commands::summarize(&q, &stocks, &rates)))
            }
            Err(e) => Err(e),
        },
        "get_stocks" => Ok(json!({ "count": stocks.len(), "stocks": stocks })),
        "get_rates" => crate::services::exchange::fetch_rates()
            .await
            .map(|r| json!(r)),
        "get_market_sessions" => Ok(json!(crate::services::session::now_sessions())),
        "get_etf_board" => crate::services::etf::fetch_board().await.map(|b| json!(b)),
        "get_stock_detail" => {
            let symbol = args.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            let market = args.get("market").and_then(|v| v.as_str());
            if symbol.is_empty() {
                Err("缺少 symbol 参数".into())
            } else {
                stock_detail(symbol, market, &state).await
            }
        }
        "get_chart" => {
            let symbol = args.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            if symbol.is_empty() {
                Err("缺少 symbol 参数".into())
            } else {
                let explicit = args
                    .get("market")
                    .and_then(|v| v.as_str())
                    .map(crate::models::Market::deserialize_market)
                    .transpose();
                match explicit {
                    Err(e) => Err(e),
                    Ok(explicit) => {
                        let market = explicit
                            .or_else(|| {
                                stocks.iter().find(|s| s.symbol == symbol).map(|s| s.market)
                            })
                            .unwrap_or_else(|| infer_market(symbol));
                        commands::fetch_chart(symbol.to_string(), market)
                            .await
                            .map(|pts| json!({ "symbol": symbol, "market": market_str(market), "points": pts }))
                    }
                }
            }
        }
        "get_kline" => {
            let symbol = args.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            if symbol.is_empty() {
                Err("缺少 symbol 参数".into())
            } else {
                let explicit = args
                    .get("market")
                    .and_then(|v| v.as_str())
                    .map(crate::models::Market::deserialize_market)
                    .transpose();
                match explicit {
                    Err(e) => Err(e),
                    Ok(explicit) => {
                        let market = explicit
                            .or_else(|| {
                                stocks.iter().find(|s| s.symbol == symbol).map(|s| s.market)
                            })
                            .unwrap_or_else(|| infer_market(symbol));
                        let period = args
                            .get("period")
                            .and_then(|v| v.as_str())
                            .map(String::from);
                        commands::fetch_kline(symbol.to_string(), market, period)
                            .await
                            .map(|series| json!(series))
                    }
                }
            }
        }
        "search_stocks" => {
            let q = args.get("q").and_then(|v| v.as_str()).unwrap_or("");
            commands::search_stocks(q.to_string())
                .await
                .map(|r| json!({ "count": r.len(), "results": r }))
        }
        "update_position" => {
            let symbol = args.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            let cost = args.get("cost").and_then(|v| v.as_f64());
            let shares = args.get("shares").and_then(|v| v.as_f64());
            match (symbol.is_empty(), cost, shares) {
                (false, Some(c), Some(s)) => state.update_stock(symbol, c, s).map(|_| {
                    notify_portfolio_changed(app);
                    json!({ "ok": true, "symbol": symbol, "cost": c, "shares": s })
                }),
                _ => Err("需要 symbol / cost / shares".into()),
            }
        }
        "add_stock" => {
            let symbol = args.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let market = args
                .get("market")
                .and_then(|v| v.as_str())
                .and_then(|s| serde_json::from_value::<crate::models::Market>(json!(s)).ok());
            match (symbol.is_empty(), name.is_empty(), market) {
                (false, false, Some(market)) => {
                    let stock = crate::models::Stock {
                        id: symbol.to_string(),
                        symbol: symbol.to_string(),
                        name: name.to_string(),
                        market,
                        cost: args.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        shares: args.get("shares").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    };
                    state.add_stock(stock).map(|_| {
                        notify_portfolio_changed(app);
                        json!({ "ok": true, "symbol": symbol })
                    })
                }
                _ => Err("需要 symbol / name / market(cn|hk|us)".into()),
            }
        }
        "remove_stock" => {
            let symbol = args.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            if symbol.is_empty() {
                Err("缺少 symbol 参数".into())
            } else {
                state.remove_stock(symbol).map(|_| {
                    notify_portfolio_changed(app);
                    json!({ "ok": true, "removed": symbol })
                })
            }
        }
        _ => Err(format!("未知工具: {}", name)),
    };
    match result {
        Ok(v) => (
            false,
            serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string()),
        ),
        Err(e) => (true, e),
    }
}
