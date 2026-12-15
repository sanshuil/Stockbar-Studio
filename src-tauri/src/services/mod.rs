//! 免费行情与汇率数据源：新浪财经、腾讯财经、Yahoo Finance、东方财富 K 线，以及股票搜索与宽基 ETF 看板。

pub mod etf;
pub mod exchange;
pub mod kline;
pub mod search;
pub mod session;
pub mod sina;
pub mod tencent;
pub mod yahoo;

use reqwest::Client;
use std::time::Duration;

/// 统一构造带 8 秒超时的 HTTP 客户端。
pub(crate) fn http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(8))
        .user_agent(concat!(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) ",
            "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0 Safari/537.36"
        ))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {e}"))
}

/// 新浪、腾讯行情接口均返回 GBK 编码文本。
pub(crate) fn decode_gbk(bytes: &[u8]) -> String {
    let (text, _, _) = encoding_rs::GBK.decode(bytes);
    text.into_owned()
}

/// 查询参数做最小 URL 编码（保留 unreserved 字符）。
pub(crate) fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// 从字符串切片中读取有限浮点数。
pub(crate) fn parse_f64(fields: &[&str], index: usize) -> Option<f64> {
    fields
        .get(index)
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
}
