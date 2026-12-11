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
const MENU_QUIT: &str = "quit_app";
/// 动态股票菜单项 id 前缀（股票 symbol 跟随其后）。
const MENU_STOCK_PREFIX: &str = "stock:";

/// 菜单栏行情自动刷新间隔（秒）。
const MENUBAR_REFRESH_SECS: u64 = 10;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::list_stocks,
            commands::add_stock,
            commands::remove_stock,
            commands::update_stock,
            commands::fetch_quotes,
            commands::fetch_rates,
            commands::fetch_chart,
            commands::search_stocks,
            commands::get_summary,
            commands::get_app_version,
            commands::set_menubar_display,
            commands::get_menubar_display,
            commands::set_menubar_mode,
            commands::get_menubar_mode,
            commands::set_menubar_symbol,
            commands::get_menubar_symbol,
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
                    // 通知前端刷新行情（前端监听该事件后调用真实接口）。
                    let _ = app.emit("tray-refresh", ());
                    show_main_window(app);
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
    let menu = build_tray_menu(&app.app_handle(), &[], None)?;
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

/// 构建托盘菜单：持仓汇总（灰）→ 股票列表 → 打开面板 / 刷新 / 退出。
/// quotes 传入时显示每只股票的涨跌，否则显示占位文字。
fn build_tray_menu(
    app: &AppHandle,
    quotes: &[Quote],
    summary: Option<&str>,
) -> tauri::Result<tauri::menu::Menu<Wry>> {
    let mut builder = MenuBuilder::new(app)
        .text("summary_disabled", summary.unwrap_or("持仓汇总加载中…"))
        .separator();
    // 预留若干股票菜单项 id（默认占位，刷新时重建）。
    let stocks = app.state::<AppState>().list_stocks();
    for stock in stocks.iter() {
        let quote = quotes.iter().find(|q| q.symbol == stock.symbol);
        let label = match quote {
            Some(q) => format!("{} {:+.2}%", short_name(&stock.name), q.change_percent),
            None => short_name(&stock.name),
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
    let menu = builder
        .separator()
        .text(MENU_OPEN, "打开面板")
        .text(MENU_ADD_STOCK, "添加股票")
        .text(MENU_REFRESH, "刷新行情")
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

/// 启动后台定时刷新：每 10 秒拉取自选行情，把第一只有持仓（无持仓则第一只）
/// 股票的「名称 价格 涨跌幅」写入菜单栏标题。
///
/// `TrayIcon` 是 Send + Sync，且 `set_title` 内部已自动切回主线程执行，
/// 因此可直接在 tokio 任务里调用。
fn spawn_menubar_refresh(app: AppHandle, tray: TrayIcon<Wry>) {
    tauri::async_runtime::spawn(async move {
        // interval 首个 tick 立即完成，保证启动后菜单栏尽快出现行情。
        let mut ticker = tokio::time::interval(Duration::from_secs(MENUBAR_REFRESH_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // 记录上一次标题：内容不变时跳过 set_title，避免菜单栏无谓重绘。
        let mut last_text = String::new();
        loop {
            ticker.tick().await;

            // 前端设置项关闭时清空菜单栏文字。
            if !app.state::<AppState>().menubar_display() {
                clear_title(&tray, &mut last_text);
                continue;
            }

            let stocks = app.state::<AppState>().list_stocks();
            if stocks.is_empty() {
                clear_title(&tray, &mut last_text);
                continue;
            }

            // 复用 fetch_quotes command 的行情聚合逻辑（新浪 + 腾讯双路）。
            let quotes = match commands::fetch_quotes(stocks.clone()).await {
                Ok(q) => q,
                Err(error) => {
                    // 拉取失败时保留上一次标题，仅记录日志等待下个周期。
                    tracing::warn!("菜单栏行情刷新失败: {}", error);
                    continue;
                }
            };
            let text = menubar_text(&stocks, &quotes, &app.state::<AppState>());

            // 同步重建托盘菜单：顶部显示持仓汇总，每只股票带实时涨跌。
            let summary_text = commands::get_summary(quotes.clone(), stocks.clone());
            let summary_label = format!(
                "持仓 ¥{:.0} · 浮盈 {:+.0}",
                summary_text.market_value, summary_text.float_pnl
            );
            if let Ok(new_menu) = build_tray_menu(&app, &quotes, Some(&summary_label)) {
                let _ = tray.set_menu(Some(new_menu));
            }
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
/// 主人要求简洁：只显示「股票简称 + 涨跌幅」，如 `英伟达 -5.46%`，不含价格。
/// 名称超过 4 个字符时截断（如「恒生科技ETF华泰柏瑞」→「恒生科技」），避免挤爆菜单栏。
/// 无任何行情时返回空串（隐藏文字）。
fn menubar_text(stocks: &[Stock], quotes: &[Quote], state: &AppState) -> String {
    let quote_of = |stock: &Stock| quotes.iter().find(|quote| quote.symbol == stock.symbol);
    let mode = state.menubar_mode();
    let picked = if mode == "fixed" {
        // 固定模式：优先用户指定的 symbol；未指定则第一只持仓股
        let symbol = state.menubar_symbol();
        if symbol.is_empty() {
            stocks
                .iter()
                .find(|stock| stock.cost > 0.0 && stock.shares > 0.0 && quote_of(stock).is_some())
                .or_else(|| stocks.iter().find(|stock| quote_of(stock).is_some()))
        } else {
            stocks
                .iter()
                .find(|stock| stock.symbol == symbol && quote_of(stock).is_some())
                .or_else(|| stocks.iter().find(|stock| quote_of(stock).is_some()))
        }
    } else {
        // 轮转模式：每 10 秒切到下一只（仅轮转有行情的股票）
        let with_quotes: Vec<&Stock> = stocks
            .iter()
            .filter(|stock| quote_of(stock).is_some())
            .collect();
        if with_quotes.is_empty() {
            None
        } else {
            let idx = state.next_rotate_index(with_quotes.len());
            Some(with_quotes[idx])
        }
    };
    match picked {
        Some(stock) => {
            let quote = quote_of(stock).expect("picked stock 必有对应行情");
            format!("{} {:+.2}%", short_name(&stock.name), quote.change_percent)
        }
        None => String::new(),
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
