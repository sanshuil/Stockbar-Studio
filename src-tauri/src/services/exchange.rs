//! 新浪财经汇率：美元/人民币、港元/人民币，返回 GBK 编码文本。

use crate::models::ExchangeRates;
use crate::services::{decode_gbk, http_client, parse_f64};

const RATE_URL: &str = "https://hq.sinajs.cn/list=fx_susdcny,fx_shkdcny";
const REFERER: &str = "https://finance.sina.com.cn";

/// 拉取 USD/CNY 与 HKD/CNY 汇率，时间取自响应自带的行情时间。
pub async fn fetch_rates() -> Result<ExchangeRates, String> {
    let bytes = http_client()?
        .get(RATE_URL)
        .header("Referer", REFERER)
        .send()
        .await
        .map_err(|e| format!("新浪汇率请求失败: {e}"))?
        .error_for_status()
        .map_err(|e| format!("新浪汇率返回异常状态: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取新浪汇率失败: {e}"))?;
    let text = decode_gbk(&bytes);
    let (usd_cny, updated_at) = parse_rate(&text, "fx_susdcny")?;
    let (hkd_cny, _) = parse_rate(&text, "fx_shkdcny")?;
    Ok(ExchangeRates {
        usd_cny,
        hkd_cny,
        updated_at,
    })
}

/// 解析 `var hq_str_xxx="...";` 格式的单条汇率，取索引 1 的价格。
fn parse_rate(text: &str, code: &str) -> Result<(f64, String), String> {
    let fields = rate_fields(text, code)?;
    let price = parse_f64(&fields, 1)
        .filter(|value| *value > 0.0)
        .ok_or_else(|| format!("新浪汇率 {code} 解析失败：字段 1 不是有效价格"))?;
    Ok((price, updated_at(&fields)))
}

/// 提取指定代码引号内的逗号分隔字段，缺行或格式异常均给出明确错误。
fn rate_fields<'a>(text: &'a str, code: &str) -> Result<Vec<&'a str>, String> {
    let prefix = format!("var hq_str_{code}=\"");
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(&prefix))
        .ok_or_else(|| format!("新浪汇率响应缺少 {code} 数据"))?;
    let rest = &line[prefix.len()..];
    let end = rest
        .find("\";")
        .or_else(|| rest.find('"'))
        .ok_or_else(|| format!("新浪汇率 {code} 格式异常：缺少结束引号"))?;
    let payload = &rest[..end];
    if payload.trim().is_empty() {
        return Err(format!("新浪汇率 {code} 数据为空"));
    }
    Ok(payload.split(',').map(str::trim).collect())
}

/// 优先用行情自带的时间与日期拼出 `YYYY-MM-DD HH:MM:SS`，否则取本地时间。
fn updated_at(fields: &[&str]) -> String {
    let time = fields.first().copied().unwrap_or("");
    let date = fields
        .iter()
        .find(|value| is_date(value))
        .copied()
        .unwrap_or("");
    if is_time(time) && !date.is_empty() {
        format!("{date} {time}")
    } else {
        now_string()
    }
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
}

fn is_time(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 8
        && bytes[2] == b':'
        && bytes[5] == b':'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 2 || i == 5 || b.is_ascii_digit())
}

fn now_string() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "var hq_str_fx_susdcny=\"14:21:01,6.6804000000,6.6805000000,,,,,,,,在岸人民币,,,,,,,2026-12-11\";\n\
                          var hq_str_fx_shkdcny=\"14:20:55,0.8531331314,0.8531331314,,,,,,,,港元兑人民币,,,,,,,2026-12-11\";";

    #[test]
    fn parses_price_and_time() {
        assert_eq!(
            parse_rate(SAMPLE, "fx_susdcny").unwrap(),
            (6.6804, "2026-12-11 14:21:01".to_string())
        );
        assert_eq!(
            parse_rate(SAMPLE, "fx_shkdcny").unwrap(),
            (0.8531331314, "2026-12-11 14:20:55".to_string())
        );
    }

    #[test]
    fn parses_real_sina_payload() {
        let real = concat!(
            "var hq_str_fx_susdcny=\"14:21:01,6.6804000000,6.6805000000,6.6786000000,55.0000000000,",
            "6.6800000000,6.6835000000,6.6780000000,6.6804000000,在岸人民币,0.0270,0.0018,0.0055,",
            "此行情由新浪财经计算得出,0.0000,0.0000,,2026-12-11\";\n",
            "var hq_str_fx_shkdcny=\"14:20:55,0.8531331314,0.8531331314,0.8526166806,9.3875670000,",
            "0.8526312199,0.8535336292,0.8525948725,0.8531331314,港元兑人民币,0.0606,0.0005,0.0009,",
            "此行情由新浪财经计算得出,0.0000,0.0000,,2026-12-11\";",
        );
        assert_eq!(parse_rate(real, "fx_susdcny").unwrap().0, 6.6804);
        assert_eq!(parse_rate(real, "fx_shkdcny").unwrap().0, 0.8531331314);
        assert_eq!(
            parse_rate(real, "fx_susdcny").unwrap().1,
            "2026-12-11 14:21:01"
        );
    }

    #[test]
    fn reports_missing_or_invalid_data() {
        assert!(parse_rate(SAMPLE, "fx_eurcny")
            .unwrap_err()
            .contains("缺少"));
        let broken = "var hq_str_fx_susdcny=\"14:21:01,abc\";";
        assert!(parse_rate(broken, "fx_susdcny")
            .unwrap_err()
            .contains("解析失败"));
    }
}
