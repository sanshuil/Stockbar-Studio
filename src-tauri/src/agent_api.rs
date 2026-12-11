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
    // 读取请求（简单场景一次 read 足够；加超长保护）。
    let mut buf = vec![0u8; 8192];
    let n = stream.read(&mut buf).await?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("").trim();

    // 解析 "GET /path?query HTTP/1.1"
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };

    if method != "GET" {
        return write_json(&mut stream, 405, &json!({"error": "仅支持 GET"})).await;
    }

    let state = app.state::<AppState>();
    let (status, body) = route(path, query, &state).await;
    write_json(&mut stream, status, &body).await
}

async fn route(path: &str, query: Option<&str>, state: &AppState) -> (u16, serde_json::Value) {
    match path {
        "/health" => (200, json!({"ok": true, "service": "stockbar-studio"})),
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
                    let summary = commands::get_summary(quotes, stocks);
                    (200, json!(summary))
                }
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/rates" => match crate::services::exchange::fetch_rates().await {
            Ok(rates) => (200, json!(rates)),
            Err(e) => (502, json!({"error": e})),
        },
        "/api/chart" => {
            let symbol = query_param(query, "symbol").unwrap_or("").to_string();
            if symbol.is_empty() {
                return (400, json!({"error": "缺少 symbol 参数，如 ?symbol=us_aapl"}));
            }
            // 从持仓列表推断市场
            let market = state
                .list_stocks()
                .iter()
                .find(|s| s.symbol == symbol)
                .map(|s| s.market)
                .unwrap_or(crate::models::Market::US);
            let m = market_str(market);
            match commands::fetch_chart(symbol.clone(), market).await {
                Ok(points) => {
                    let pts: Vec<ChartPoint> = points;
                    (200, json!({"symbol": symbol, "market": m, "count": pts.len(), "points": pts}))
                }
                Err(e) => (502, json!({"error": e})),
            }
        }
        "/api/search" => {
            let kw = query_param(query, "q").unwrap_or("").to_string();
            if kw.is_empty() {
                return (400, json!({"error": "缺少 q 参数，如 ?q=苹果"}));
            }
            match commands::search_stocks(kw).await {
                Ok(results) => (200, json!({"count": results.len(), "results": results})),
                Err(e) => (502, json!({"error": e})),
            }
        }
        _ => (404, json!({"error": "未找到端点", "hint": "GET /health, /api/stocks, /api/quotes, /api/portfolio, /api/rates, /api/chart?symbol=, /api/search?q="})),
    }
}

/// 从 query string 取参数值（简单 URL 解码：仅处理 %20 与 +）。
fn query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn market_str(m: crate::models::Market) -> &'static str {
    match m {
        crate::models::Market::CN => "cn",
        crate::models::Market::HK => "hk",
        crate::models::Market::US => "us",
    }
}

async fn write_json(stream: &mut TcpStream, status: u16, body: &serde_json::Value) -> std::io::Result<()> {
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
