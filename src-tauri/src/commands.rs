//! 暴露给前端的 Tauri commands。

use crate::models::{
    ChartPoint, EtfBoard, ExchangeRates, KlinePeriod, KlineSeries, Market, PortfolioSummary, Quote,
    SearchResult, Stock,
};
use crate::services::search;
use crate::services::{etf, exchange, kline, sina, tencent, yahoo};
use crate::state::AppState;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tauri::State;
use tauri::{Size, Window};

#[tauri::command]
pub fn list_stocks(state: State<'_, AppState>) -> Vec<Stock> {
    state.list_stocks()
}

#[tauri::command]
pub fn add_stock(
    state: State<'_, AppState>,
    symbol: String,
    name: String,
    market: Market,
    cost: f64,
    shares: f64,
) -> Result<(), String> {
    let symbol = symbol.trim().to_string();
    if symbol.is_empty() {
        return Err("股票代码不能为空".to_string());
    }
    let id = format!("{}:{}", market_code(&market), symbol.to_lowercase());
    state.add_stock(Stock {
        id,
        name,
        market,
        symbol,
        cost,
        shares,
    })
}

#[tauri::command]
pub fn remove_stock(state: State<'_, AppState>, symbol: String) -> Result<(), String> {
    state.remove_stock(symbol.trim())
}

#[tauri::command]
pub fn update_stock(
    state: State<'_, AppState>,
    symbol: String,
    cost: f64,
    shares: f64,
) -> Result<(), String> {
    state.update_stock(symbol.trim(), cost, shares)
}

/// A股和美股走新浪，港股走腾讯，两路请求并行发出。
#[tauri::command]
pub async fn fetch_quotes(stocks: Vec<Stock>) -> Result<Vec<Quote>, String> {
    let mut sina_codes = Vec::new();
    let mut hk_codes = Vec::new();
    let mut sina_symbols = HashMap::new();
    let mut hk_symbols = HashMap::new();

    for stock in &stocks {
        match stock.market {
            Market::CN => {
                let code = cn_code(&stock.symbol);
                sina_symbols.insert(code.clone(), stock.symbol.clone());
                sina_codes.push(code);
            }
            Market::US => {
                let code = format!("gb_{}", us_ticker(&stock.symbol));
                sina_symbols.insert(code.clone(), stock.symbol.clone());
                sina_codes.push(code);
            }
            Market::HK => {
                let code = hk_code(&stock.symbol);
                hk_symbols.insert(code.clone(), stock.symbol.clone());
                hk_codes.push(code);
            }
        }
    }

    let (sina_result, hk_result) = tokio::join!(
        sina::fetch_quotes(&sina_codes),
        tencent::fetch_quotes(&hk_codes)
    );
    let mut quotes = Vec::new();
    let mut errors = Vec::new();

    match sina_result {
        Ok(result) => {
            for mut quote in result {
                if let Some(original) = sina_symbols.get(&quote.symbol) {
                    quote.symbol = original.clone();
                }
                quotes.push(quote);
            }
        }
        Err(error) => errors.push(error),
    }
    match hk_result {
        Ok(result) => {
            for mut quote in result {
                if let Some(original) = hk_symbols.get(&quote.symbol) {
                    quote.symbol = original.clone();
                }
                quotes.push(quote);
            }
        }
        Err(error) => errors.push(error),
    }

    if quotes.is_empty() && !errors.is_empty() && !stocks.is_empty() {
        return Err(errors.join("；"));
    }
    Ok(quotes)
}

/// 拉取 USD/CNY 与 HKD/CNY 实时汇率，供前端做多币种盈亏换算。
#[tauri::command]
pub async fn fetch_rates() -> Result<ExchangeRates, String> {
    fetch_rates_cached().await
}

/// 宽基 ETF 看板：核心池成交额、同时点放量倍数、主动净买入，用于推测「国家队」动向。
#[tauri::command]
pub async fn get_etf_board() -> Result<EtfBoard, String> {
    etf::fetch_board().await
}

#[tauri::command]
pub async fn fetch_chart(symbol: String, market: Market) -> Result<Vec<ChartPoint>, String> {
    match market {
        Market::US => yahoo::fetch_chart(&symbol).await,
        Market::CN => tencent::fetch_chart(&cn_code(&symbol)).await,
        Market::HK => tencent::fetch_chart(&hk_code(&symbol)).await,
    }
}

/// 个股 K 线（蜡烛）：period 可选 day/week/month/m1/m5/m15，默认日 K。
#[tauri::command]
pub async fn fetch_kline(
    symbol: String,
    market: Market,
    period: Option<String>,
) -> Result<KlineSeries, String> {
    let period = KlinePeriod::parse(period.as_deref().unwrap_or("day"))?;
    let code = match market {
        Market::CN => cn_code(&symbol),
        Market::HK => hk_code(&symbol),
        Market::US => symbol.clone(),
    };
    kline::fetch_kline(&symbol, &code, market, period).await
}

#[tauri::command]
pub async fn search_stocks(keyword: String) -> Result<Vec<SearchResult>, String> {
    search::search(&keyword).await
}

/// 最近一次成功拉取的汇率（前端 init 会调用 fetch_rates 刷新，兜底默认值与前端一致）。
static LAST_RATES: OnceLock<Mutex<ExchangeRates>> = OnceLock::new();
fn last_rates() -> &'static Mutex<ExchangeRates> {
    LAST_RATES.get_or_init(|| {
        Mutex::new(ExchangeRates {
            usd_cny: 6.68,
            hkd_cny: 0.853,
            updated_at: String::new(),
        })
    })
}

/// 把某市场本币金额换算成人民币（口径与前端 toCNY 一致）。
fn to_cny(value: f64, market: Market, rates: &ExchangeRates) -> f64 {
    match market {
        Market::CN => value,
        Market::HK => value * rates.hkd_cny,
        Market::US => value * rates.usd_cny,
    }
}

/// 根据行情与持仓计算日盈亏、浮动盈亏、市值；统一换算成人民币，未持仓不计入。
pub fn summarize(quotes: &[Quote], stocks: &[Stock], rates: &ExchangeRates) -> PortfolioSummary {
    let mut summary = PortfolioSummary::default();
    for stock in stocks {
        if stock.cost <= 0.0 || stock.shares <= 0.0 {
            continue;
        }
        let Some(quote) = quotes.iter().find(|item| item.symbol == stock.symbol) else {
            continue;
        };
        // 日盈亏必须保留涨跌符号：昨收 = 现价 /(1+涨跌幅)，当日变动 = 现价 - 昨收
        let day =
            quote.price * quote.change_percent / (100.0 + quote.change_percent) * stock.shares;
        summary.day_pnl += to_cny(day, stock.market, rates);
        summary.float_pnl += to_cny(
            (quote.price - stock.cost) * stock.shares,
            stock.market,
            rates,
        );
        summary.market_value += to_cny(quote.price * stock.shares, stock.market, rates);
    }
    // 暂无现金账本，总资产按持仓市值计算。
    summary.total = summary.market_value;
    summary
}

#[tauri::command]
pub fn get_summary(quotes: Vec<Quote>, stocks: Vec<Stock>) -> PortfolioSummary {
    let rates = last_rates()
        .lock()
        .map(|r| r.clone())
        .unwrap_or(ExchangeRates {
            usd_cny: 6.68,
            hkd_cny: 0.853,
            updated_at: String::new(),
        });
    summarize(&quotes, &stocks, &rates)
}

/// 拉取汇率并缓存，供 /api/portfolio、MCP 与托盘汇总使用同一口径。
pub async fn fetch_rates_cached() -> Result<ExchangeRates, String> {
    let rates = exchange::fetch_rates().await?;
    if let Ok(mut guard) = last_rates().lock() {
        *guard = rates.clone();
    }
    Ok(rates)
}

#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// 设置是否在菜单栏显示实时行情（前端设置项联动）。
#[tauri::command]
pub fn set_menubar_display(state: State<'_, AppState>, enabled: bool) {
    state.set_menubar_display(enabled);
}

/// 读取菜单栏行情显示开关。
#[tauri::command]
pub fn get_menubar_display(state: State<'_, AppState>) -> bool {
    state.menubar_display()
}

/// 设置菜单栏显示模式：fixed（固定单只）/ rotate（轮转所有自选股）。
#[tauri::command]
pub fn set_menubar_mode(state: State<'_, AppState>, mode: String) {
    state.set_menubar_mode(&mode);
}

/// 读取菜单栏显示模式。
#[tauri::command]
pub fn get_menubar_mode(state: State<'_, AppState>) -> String {
    state.menubar_mode()
}

/// 设置固定模式下显示的股票 symbol（空字符串 = 自动选第一只持仓股）。
#[tauri::command]
pub fn set_menubar_symbol(state: State<'_, AppState>, symbol: String) {
    state.set_menubar_symbol(&symbol);
}

/// 读取固定模式下的股票 symbol。
#[tauri::command]
pub fn get_menubar_symbol(state: State<'_, AppState>) -> String {
    state.menubar_symbol()
}

/// 设置菜单栏隐私模式：off（标准）/ stealth（隐蔽：仅数字代号与涨跌、托盘打码）/ icon（仅图标）。
#[tauri::command]
pub fn set_menubar_privacy(state: State<'_, AppState>, mode: String) -> String {
    state.set_menubar_privacy(&mode)
}

/// 读取菜单栏隐私模式。
#[tauri::command]
pub fn get_menubar_privacy(state: State<'_, AppState>) -> String {
    state.menubar_privacy()
}

/// 同步主界面「隐藏金额」开关到后端（用于托盘汇总打码）。
#[tauri::command]
pub fn set_hide_amount(state: State<'_, AppState>, hidden: bool) {
    state.set_hide_amount(hidden);
}

/// 读取主界面「隐藏金额」开关状态。
#[tauri::command]
pub fn get_hide_amount(state: State<'_, AppState>) -> bool {
    state.hide_amount()
}

/// 设置行情自动刷新间隔（秒，3～300），菜单栏后台任务与主界面同步生效。
#[tauri::command]
pub fn set_refresh_interval(state: State<'_, AppState>, secs: u64) -> u64 {
    state.set_refresh_secs(secs)
}

/// 读取行情自动刷新间隔（秒）。
#[tauri::command]
pub fn get_refresh_interval(state: State<'_, AppState>) -> u64 {
    state.refresh_secs()
}

fn market_code(market: &Market) -> &'static str {
    match market {
        Market::CN => "cn",
        Market::HK => "hk",
        Market::US => "us",
    }
}

fn cn_code(symbol: &str) -> String {
    let value = symbol.trim().to_lowercase();
    if value.starts_with("sh") || value.starts_with("sz") || value.starts_with("bj") {
        return value;
    }
    if value.len() == 6 && value.bytes().all(|b| b.is_ascii_digit()) {
        let prefix = if value.starts_with('5') || value.starts_with('6') || value.starts_with('9') {
            "sh"
        } else {
            "sz"
        };
        return format!("{prefix}{value}");
    }
    value
}

fn hk_code(symbol: &str) -> String {
    let value = symbol.trim().to_lowercase();
    if value.starts_with("hk") {
        return value;
    }
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    format!("hk{:0>5}", digits)
}

fn us_ticker(symbol: &str) -> String {
    let value = symbol.trim().to_lowercase();
    let raw = value.trim_start_matches("us_").trim_start_matches("gb_");
    // 兼容历史带交易所后缀的美股代码（如 us_rklb.oq / us_tsla.oq），剥离后缀以匹配新浪 gb_xxx
    for suffix in [".oq", ".n", ".am", ".a", ".o", ".k", ".p", ".us"] {
        if let Some(base) = raw.strip_suffix(suffix) {
            if !base.is_empty() {
                return base.to_string();
            }
        }
    }
    raw.to_string()
}

/// 切换窗口形态：compact（简洁浮窗 452×720，可缩放）/ detail（详细工作台 1000×680，可缩放）。
#[tauri::command]
pub fn set_window_mode(window: Window, mode: &str) -> Result<(), String> {
    let (w, h, mw, mh) = if mode == "detail" {
        (1000.0, 680.0, 760.0, 520.0)
    } else {
        (452.0, 720.0, 360.0, 460.0)
    };
    window
        .set_min_size(Some(Size::Logical(tauri::LogicalSize {
            width: mw,
            height: mh,
        })))
        .map_err(|e| e.to_string())?;
    window.set_resizable(true).map_err(|e| e.to_string())?;
    window
        .set_size(Size::Logical(tauri::LogicalSize {
            width: w,
            height: h,
        }))
        .map_err(|e| e.to_string())?;
    Ok(())
}
