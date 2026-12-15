//! 前后端共享的数据模型。

use serde::{Deserialize, Serialize};

/// 市场类型：A股 / 港股 / 美股，前端使用小写字符串 `cn` / `hk` / `us`。
#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Market {
    CN,
    HK,
    US,
}

/// 一只被关注的股票（含持仓成本）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stock {
    pub id: String,
    pub name: String,
    pub market: Market,
    pub symbol: String,
    pub cost: f64,
    pub shares: f64,
}

/// 实时行情快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub price: f64,
    pub change_percent: f64,
    /// 盘前/盘后/夜盘描述，例如「夜盘 351.75 +0.74%」；无盘外行情时为空串。
    pub session: String,
    /// 盘前/盘后/夜盘价格，无数据时为 None。
    pub session_price: Option<f64>,
    /// 盘前/盘后/夜盘涨跌幅（%），无数据时为 None。
    #[serde(default)]
    pub session_change: Option<f64>,
    /// 行情时间，格式 `YYYY-MM-DD HH:MM:SS`。
    pub updated_at: String,
}

/// 实时汇率：1 单位外币可兑换的人民币金额。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExchangeRates {
    pub usd_cny: f64,
    pub hkd_cny: f64,
    /// 行情时间，格式 `YYYY-MM-DD HH:MM:SS`。
    pub updated_at: String,
}

/// 持仓汇总。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PortfolioSummary {
    pub day_pnl: f64,
    pub float_pnl: f64,
    pub market_value: f64,
    /// 总资产；当前无现金账本，等于持仓市值。
    pub total: f64,
}

/// 搜索结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub symbol: String,
    pub name: String,
    pub market: Market,
}

/// 分时图上的一个点。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartPoint {
    /// `HH:MM` 格式；美股为美东时间（含盘前盘后）。
    pub time: String,
    pub price: f64,
    pub avg_price: f64,
}

/// K 线周期：分钟线（1/5/15 分）与日 / 周 / 月线。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KlinePeriod {
    M1,
    M5,
    M15,
    Day,
    Week,
    Month,
}

impl KlinePeriod {
    /// 解析前端 / Agent 传入的周期字符串，空值默认日 K。
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_lowercase().as_str() {
            "" | "day" | "d" | "1d" => Ok(Self::Day),
            "week" | "w" | "1w" => Ok(Self::Week),
            "month" | "mon" | "1mo" => Ok(Self::Month),
            "m1" | "1m" => Ok(Self::M1),
            "m5" | "5m" => Ok(Self::M5),
            "m15" | "15m" => Ok(Self::M15),
            other => Err(format!(
                "不支持的 K 线周期: {other}（可选 day/week/month/m1/m5/m15）"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::M1 => "m1",
            Self::M5 => "m5",
            Self::M15 => "m15",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    pub fn is_intraday(self) -> bool {
        matches!(self, Self::M1 | Self::M5 | Self::M15)
    }
}

/// 一根 K 线。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candle {
    /// 日线及以上为 `YYYY-MM-DD`，分钟线为 `MM-DD HH:MM`（交易所本地时间）。
    pub label: String,
    pub open: f64,
    pub close: f64,
    pub high: f64,
    pub low: f64,
    /// 成交量统一为「股」（A股接口返回的「手」已乘 100）。
    pub volume: f64,
}

/// 一段 K 线序列及区间统计（区间涨跌以第一根开盘价为基准）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KlineSeries {
    pub symbol: String,
    pub market: Market,
    pub period: KlinePeriod,
    pub candles: Vec<Candle>,
    pub base_price: f64,
    pub change_percent: f64,
    pub high: f64,
    pub low: f64,
    pub volume: f64,
}

impl KlineSeries {
    pub fn new(symbol: String, market: Market, period: KlinePeriod, candles: Vec<Candle>) -> Self {
        let base_price = candles.first().map(|c| c.open).unwrap_or(0.0);
        let last = candles.last().map(|c| c.close).unwrap_or(0.0);
        let high = candles.iter().map(|c| c.high).fold(f64::NAN, f64::max);
        let low = candles.iter().map(|c| c.low).fold(f64::NAN, f64::min);
        Self {
            symbol,
            market,
            period,
            base_price,
            change_percent: if base_price > 0.0 {
                (last - base_price) / base_price * 100.0
            } else {
                0.0
            },
            high: if high.is_finite() { high } else { 0.0 },
            low: if low.is_finite() { low } else { 0.0 },
            volume: candles.iter().map(|c| c.volume).sum(),
            candles,
        }
    }
}

/// 宽基 ETF 看板里的单只 ETF。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EtfRow {
    /// 腾讯行情代码，如 `sh510300`。
    pub symbol: String,
    pub name: String,
    /// 跟踪指数名称。
    pub index_name: String,
    /// 是否属于宽基核心池（参与「国家队」合计口径）。
    pub core: bool,
    pub price: f64,
    pub change_percent: f64,
    /// 当前累计成交额（元）。
    pub amount: f64,
    /// 流通市值（亿元），作为规模近似。
    pub scale: Option<f64>,
    /// 之前 20 个交易日的日均成交额（元）。
    pub avg20_amount: Option<f64>,
    /// 较 20 日均额的放量倍数，已按同时点进度对齐。
    pub ratio: Option<f64>,
    /// 主动净买入（元）= (外盘 − 内盘) ÷ (外盘 + 内盘) × 成交额。
    pub active_net: Option<f64>,
    /// 之前 30 个交易日的每日成交额（元），用于迷你图。
    pub sparkline: Vec<f64>,
}

/// 宽基 ETF 看板。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EtfBoard {
    /// 数据日期 `YYYY-MM-DD`（北京时间）。
    pub date: String,
    /// 数据时间 `HH:MM`（北京时间）。
    pub time: String,
    /// `pre` 盘前 / `trading` 交易中 / `closed` 已收盘或休市。
    pub state: String,
    /// 历史上到此刻为止已走完全天成交额的平均比例（0–1）。
    pub progress: f64,
    /// 核心池合计成交额（元）。
    pub amount: f64,
    /// 基准 = 20 日均额合计 × 同时点进度（元）。
    pub baseline: Option<f64>,
    /// 合计成交额 ÷ 基准。
    pub ratio: Option<f64>,
    /// 核心池合计主动净买入（元）。
    pub net: Option<f64>,
    /// 按成交额加权的涨跌幅（%）。
    pub weighted_change: Option<f64>,
    pub rows: Vec<EtfRow>,
}
