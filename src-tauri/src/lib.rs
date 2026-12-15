//! Stockbar Studio Tauri 2 后端入口。

mod agent_api;
mod commands;
mod models;
mod services;
mod state;

use std::time::Duration;

use crate::models::{Quote, Stock};
use state::AppState;
use tauri::menu::{MenuBuilder, MenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{App, AppHandle, Emitter, Manager, Wry};

/// 托盘菜单项 id。
const MENU_OPEN: &str = "open_panel";
const MENU_ADD_STOCK: &str = "add_stock";
const MENU_REFRESH: &str = "refresh_quotes";
const MENU_TOGGLE_PRIVACY: &str = "toggle_menubar_privacy";
const MENU_QUIT: &str = "quit_app";
/// 动态股票菜单项 id 前缀（股票 symbol 跟随其后）。
const MENU_STOCK_PREFIX: &str = "stock:";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::list_stocks,
            commands::add_stock,
            commands::remove_stock,
            commands::update_stock,
            commands::fetch_quotes,
            commands::fetch_rates,
            commands::fetch_chart,
            commands::fetch_kline,
            commands::search_stocks,
            commands::get_summary,
            commands::get_app_version,
            commands::set_menubar_display,
            commands::get_menubar_display,
            commands::set_menubar_mode,
            commands::get_menubar_mode,
            commands::set_menubar_symbol,
            commands::get_menubar_symbol,
            commands::set_menubar_privacy,
            commands::get_menubar_privacy,
            commands::set_hide_amount,
            commands::get_hide_amount,
            commands::set_refresh_interval,
            commands::get_refresh_interval,
            commands::set_window_mode,
            commands::get_etf_board,
        ])
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            match id {
                MENU_OPEN => show_main_window(app),
                MENU_ADD_STOCK => {
                    // 通知前端打开「添加股票」弹层。
                    let _ = app.emit("tray-add-stock", ());
                    show_main_window(app);
                }
                MENU_REFRESH => {
                    // 后台静默立即刷新行情，不弹出主窗口；
                    // 后台拉取完成后自动更新菜单栏、托盘菜单并推送到前端。
                    app.state::<AppState>().request_menubar_refresh();
                }
                MENU_TOGGLE_PRIVACY => {
                    // 静默切换隐私模式，不弹出主窗口，并通知前端同步设置状态。
                    let next = app.state::<AppState>().toggle_menubar_privacy();
                    let _ = app.emit("menubar-privacy-changed", next);
                }
                MENU_QUIT => app.exit(0),
                _ if id.starts_with(MENU_STOCK_PREFIX) => {
                    // 点击股票项：显示面板，前端据 symbol 打开对应详情。
                    let symbol = &id[MENU_STOCK_PREFIX.len()..];
                    let _ = app.emit("tray-open-stock", symbol.to_string());
                    show_main_window(app);
                }
                _ => {}
            }
        })
        .setup(|app| {
            // 菜单栏托盘：标题显示简洁行情，左键点击弹出信息菜单。
            let tray = setup_tray(app)?;
            // 关闭主窗口只隐藏不退出（菜单栏程序惯例）。
            setup_close_to_hide(app);
            // 后台定时任务：每 10 秒拉一次行情，刷新标题并重建菜单。
            spawn_menubar_refresh(app.handle().clone(), tray);
            // 本地 HTTP API：供 AI agent 通过 curl 调用行情/持仓数据。
            agent_api::spawn_agent_api(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Stockbar Studio 失败");
}

/// 创建系统菜单栏托盘：**不显示图标**，只用文字显示行情（主人要求）。
/// macOS 上 `.title()` 即菜单栏中显示的文字，后台任务会通过 `set_title` 动态更新。
/// 左键点击弹出信息菜单。Tauri 要求托盘必须有 icon，这里用 1x1 透明图占位。
fn setup_tray(app: &mut App) -> tauri::Result<TrayIcon<Wry>> {
    let menu = build_tray_menu(app.app_handle(), &[], None, None)?;
    // 透明占位图标在 macOS 上会导致状态项不渲染，改用模板模式的最小图标：
    // 先用应用图标创建，随后设为 template（纯轮廓、随主题变色），视觉上接近"无图标"。
    let icon = app.default_window_icon().unwrap().clone();
    TrayIconBuilder::new()
        .icon(icon)
        .icon_as_template(true)
        .tooltip("Stockbar Studio")
        .title("")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .build(app)
}

/// 构建托盘菜单：持仓汇总（灰）→ 股票列表 → 打开面板 / 立即刷新 / 隐蔽模式 / 退出。
/// 隐私模式或主界面「隐藏金额」开启时，汇总行自动打码；隐私模式下股票名同步脱敏为代码。
fn build_tray_menu(
    app: &AppHandle,
    quotes: &[Quote],
    summary: Option<&str>,
    last_updated: Option<&str>,
) -> tauri::Result<tauri::menu::Menu<Wry>> {
    let state = app.state::<AppState>();
    let privacy = state.menubar_privacy();
    let is_private = privacy != "off";
    let mask_summary = is_private || state.hide_amount();
    let summary_text = if mask_summary {
        "持仓 ••••• · 浮盈 •••••"
    } else {
        summary.unwrap_or("持仓汇总加载中…")
    };

    let mut builder = MenuBuilder::new(app)
        .text("summary_disabled", summary_text)
        .separator();
    // 预留若干股票菜单项 id（默认占位，刷新时重建）。
    let stocks = state.list_stocks();
    for stock in stocks.iter() {
        let quote = quotes.iter().find(|q| q.symbol == stock.symbol);
        let display_name = if is_private {
            stealth_code(&stock.symbol)
        } else {
            short_name(&stock.name)
        };
        let label = match quote {
            Some(q) => {
                let chg = q.session_change.unwrap_or(q.change_percent);
                if !is_private && !q.session.is_empty() {
                    let tag = q.session.split_whitespace().next().unwrap_or("盘外");
                    format!("{} {:+.2}% · {}", display_name, chg, tag)
                } else {
                    format!("{} {:+.2}%", display_name, chg)
                }
            }
            None => display_name,
        };
        let item = MenuItem::with_id(
            app,
            format!("{}{}", MENU_STOCK_PREFIX, stock.symbol),
            label,
            false,
            None::<&str>,
        )?;
        // Menu 内部持有 Arc 副本，临时 item 被 drop 后菜单项仍有效。
        builder = builder.item(&item);
    }
    let privacy_label = match privacy.as_str() {
        "stealth" => "隐蔽模式：已开启 ✓",
        "icon" => "纯图标隐蔽：已开启 ✓",
        _ => "开启隐蔽模式",
    };
    let refresh_secs = state.refresh_secs();
    let refresh_label = match last_updated {
        Some(ts) => format!("立即刷新（每 {}s 自动 · {}）", refresh_secs, ts),
        None => format!("立即刷新（每 {}s 自动）", refresh_secs),
    };
    let menu = builder
        .separator()
        .text(MENU_TOGGLE_PRIVACY, privacy_label)
        .text(MENU_OPEN, "打开面板")
        .text(MENU_ADD_STOCK, "添加股票")
        .text(MENU_REFRESH, refresh_label)
        .text(MENU_QUIT, "退出")
        .build()?;
    Ok(menu)
}

/// 显示并聚焦主窗口。经菜单栏打开时通知前端切回简洁模式（主人要求：菜单栏入口=简洁）。
fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
        // 通知前端：这次是从菜单栏打开的，强制简洁模式 + 恢复浮窗尺寸
        let _ = app.emit("menubar-open", ());
    }
}

/// 拦截主窗口关闭请求：不真正退出，仅隐藏窗口，托盘图标保持可用。
fn setup_close_to_hide(app: &App) {
    if let Some(window) = app.get_webview_window("main") {
        let handle = window.clone();
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = handle.hide();
            }
        });
    }
}

/// 启动后台定时刷新：按用户设置的刷新间隔（默认 10 秒）自动拉取自选行情，
/// 同时监听设置/隐私/手动刷新信号：
/// - 定时到达或点击「立即刷新」时静默拉取最新行情，同步更新菜单栏、托盘菜单并推送给前端；
/// - 隐私/模式变更时复用缓存行情 0 延迟重绘菜单栏与托盘菜单。
///
/// `TrayIcon` 是 Send + Sync，且 `set_title` 内部已自动切回主线程执行，
/// 因此可直接在 tokio 任务里调用。
fn spawn_menubar_refresh(app: AppHandle, tray: TrayIcon<Wry>) {
    tauri::async_runtime::spawn(async move {
        // interval 首个 tick 立即完成，保证启动后菜单栏尽快出现行情。
        let mut current_secs = app.state::<AppState>().refresh_secs();
        let mut ticker = tokio::time::interval(Duration::from_secs(current_secs));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let notifier = app.state::<AppState>().menubar_notifier();
        // 记录上一次标题、缓存行情与最后刷新时间：设置/隐私切换时无需等待网络即可秒刷。
        let mut last_text = String::new();
        let mut cached_quotes: Vec<Quote> = Vec::new();
        let mut last_updated: Option<String> = None;
        loop {
            let from_timer = tokio::select! {
                _ = ticker.tick() => true,
                _ = notifier.notified() => false,
            };

            let state = app.state::<AppState>();
            let desired_secs = state.refresh_secs();
            if desired_secs != current_secs {
                current_secs = desired_secs;
                let period = Duration::from_secs(current_secs);
                ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            }

            let forced = state.take_force_refresh();
            let stocks = state.list_stocks();
            let missing_any = stocks
                .iter()
                .any(|s| !cached_quotes.iter().any(|q| q.symbol == s.symbol));

            // 定时 tick、手动立即刷新、尚无缓存或新增股票缺行情时拉取最新数据；
            // 纯设置/隐私切换直接复用缓存 0 延迟重绘。
            let need_fetch = from_timer || forced || cached_quotes.is_empty() || missing_any;
            if need_fetch && !stocks.is_empty() {
                match commands::fetch_quotes(stocks.clone()).await {
                    Ok(q) => {
                        cached_quotes = q;
                        last_updated = Some(chrono::Local::now().format("%H:%M:%S").to_string());
                        // 静默推送最新行情给前端，窗口隐藏或打开都能保持同步且避免重复请求。
                        let _ = app.emit("quotes-updated", &cached_quotes);
                        if forced {
                            ticker.reset();
                        }
                    }
                    Err(error) => {
                        tracing::warn!("菜单栏行情刷新失败: {}", error);
                        if cached_quotes.is_empty() {
                            continue;
                        }
                    }
                }
            }

            // 同步重建托盘菜单（即使关闭菜单栏文字或开启纯图标隐蔽，托盘菜单仍保持最新）。
            let summary_label = if !cached_quotes.is_empty() {
                let summary_text = commands::get_summary(cached_quotes.clone(), stocks.clone());
                Some(format!(
                    "持仓 ¥{:.0} · 浮盈 {:+.0}",
                    summary_text.market_value, summary_text.float_pnl
                ))
            } else {
                None
            };
            if let Ok(new_menu) = build_tray_menu(
                &app,
                &cached_quotes,
                summary_label.as_deref(),
                last_updated.as_deref(),
            ) {
                let _ = tray.set_menu(Some(new_menu));
            }

            // 前端关闭菜单栏显示、自选为空、或处于「纯图标」隐蔽模式时清空顶部文字。
            if !state.menubar_display() || stocks.is_empty() || state.menubar_privacy() == "icon" {
                clear_title(&tray, &mut last_text);
                continue;
            }

            let text = menubar_text(&stocks, &cached_quotes, &state, from_timer);
            if text != last_text {
                if let Err(error) = tray.set_title(Some(&text)) {
                    tracing::warn!("更新菜单栏标题失败: {}", error);
                }
                last_text = text;
            }
        }
    });
}

/// 菜单栏文案为空时统一走这里清空，并同步本地缓存避免重复清空。
fn clear_title(tray: &TrayIcon<Wry>, last_text: &mut String) {
    if !last_text.is_empty() {
        last_text.clear();
        if let Err(error) = tray.set_title(Some("")) {
            tracing::warn!("清空菜单栏标题失败: {}", error);
        }
    }
}

/// 从自选列表选一只展示：优先第一只有持仓且有行情的股票，其次第一只有行情的股票。
/// - 标准模式（off）：「简称 + 涨跌幅」，如 `会稽山 +3.79%`，不含价格。
/// - 隐蔽模式（stealth）：隐藏中文股名与 `%`，仅显示数字/短码与涨跌点数，如 `1579 +3.8` / `0100 -5.3`。
/// - 纯图标模式（icon）：由调用方清空标题。
fn menubar_text(
    stocks: &[Stock],
    quotes: &[Quote],
    state: &AppState,
    advance_rotate: bool,
) -> String {
    let quote_of = |stock: &Stock| quotes.iter().find(|quote| quote.symbol == stock.symbol);
    // 按市场实际交易时段过滤：A/H 收盘或午休时不显示；美股按 23/5 时段，周末与 20:00-21:00 ET 休市。
    let open_with_quotes: Vec<&Stock> = stocks
        .iter()
        .filter(|stock| crate::services::session::market_trading(stock.market))
        .filter(|stock| quote_of(stock).is_some())
        .collect();
    let mode = state.menubar_mode();
    let picked = if mode == "fixed" {
        // 固定模式：指定股票休市时保持空白，不跳到另一市场；未指定时优先当前开市的持仓股。
        let symbol = state.menubar_symbol();
        if symbol.is_empty() {
            open_with_quotes
                .iter()
                .copied()
                .find(|stock| stock.cost > 0.0 && stock.shares > 0.0)
                .or_else(|| open_with_quotes.first().copied())
        } else {
            open_with_quotes
                .iter()
                .copied()
                .find(|stock| stock.symbol == symbol)
        }
    } else if open_with_quotes.is_empty() {
        None
    } else {
        // 轮转模式只遍历当前开市且有行情的市场标的。
        let idx = if advance_rotate {
            state.next_rotate_index(open_with_quotes.len())
        } else {
            state.current_rotate_index(open_with_quotes.len())
        };
        Some(open_with_quotes[idx])
    };
    match picked {
        Some(stock) => {
            let quote = quote_of(stock).expect("picked stock 必有对应行情");
            let chg = quote.session_change.unwrap_or(quote.change_percent);
            if state.menubar_privacy() == "stealth" {
                format!("{} {:+.1}", stealth_short(&stock.symbol), chg)
            } else {
                format!("{} {:+.2}%", short_name(&stock.name), chg)
            }
        }
        None => String::new(),
    }
}

/// 隐蔽模式托盘列表用脱敏代码：`sh601579` → `601579`、`hk00100` → `00100`、`us_nvda` → `NVDA`。
fn stealth_code(symbol: &str) -> String {
    let raw = symbol.trim();
    let lower = raw.to_lowercase();
    let stripped = lower
        .strip_prefix("sh")
        .or_else(|| lower.strip_prefix("sz"))
        .or_else(|| lower.strip_prefix("bj"))
        .or_else(|| lower.strip_prefix("hk"))
        .or_else(|| lower.strip_prefix("us_"))
        .or_else(|| lower.strip_prefix("gb_"))
        .unwrap_or(&lower);
    let base = stripped.split('.').next().unwrap_or(stripped);
    base.to_uppercase()
}

/// 隐蔽模式顶部菜单栏用超短代号：数字代码取后 4 位（`601579`→`1579`、`00100`→`0100`），字母取前 4 位大写。
fn stealth_short(symbol: &str) -> String {
    let code = stealth_code(symbol);
    if code.chars().all(|c| c.is_ascii_digit()) && code.len() > 4 {
        code[code.len() - 4..].to_string()
    } else {
        code.chars().take(4).collect()
    }
}

/// 菜单栏显示用简称：最多保留 4 个字符，超出截断（中文按字符计）。
fn short_name(name: &str) -> String {
    let mut chars = name.chars();
    let taken: String = chars.by_ref().take(4).collect();
    if chars.next().is_some() {
        // 截断后若以「ETF」「科技」等结尾可以更自然，这里统一加省略号
        format!("{}…", taken)
    } else {
        taken
    }
}
