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
    /// 盘前/盘后描述，例如「盘后 341.90 +0.15%」；无盘外行情时为空串。
    pub session: String,
    /// 盘前/盘后价格，无数据时为 None。
    pub session_price: Option<f64>,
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
