//! 自选股列表与菜单栏偏好的内存状态及本地 JSON 持久化（含滚动备份）。

use crate::models::{Market, Stock};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Notify;
use tracing::warn;

/// 最多保留 10 份滚动备份。
const MAX_BACKUPS: usize = 10;

/// 默认自动刷新间隔（秒）。
pub const DEFAULT_REFRESH_SECS: u64 = 10;

/// 校验并钳制刷新间隔（3～300 秒）。
pub fn normalize_refresh_secs(secs: u64) -> u64 {
    secs.clamp(3, 300)
}

/// 持久化到本地 `settings.json` 的菜单栏与隐私偏好，保证重启后从第 0 秒即生效。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct UiSettings {
    menubar_display: bool,
    menubar_mode: String,
    menubar_symbol: String,
    /// 菜单栏隐私模式："off" 标准 / "stealth" 隐蔽（代码+涨跌、托盘打码）/ "icon" 仅图标。
    menubar_privacy: String,
    /// 主界面顶部「隐藏金额」开关状态，同步给托盘汇总行打码。
    hide_amount: bool,
    /// 行情自动刷新间隔（秒），菜单栏与主界面共用。
    refresh_secs: u64,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            menubar_display: true,
            menubar_mode: "rotate".to_string(),
            menubar_symbol: String::new(),
            menubar_privacy: "off".to_string(),
            hide_amount: false,
            refresh_secs: DEFAULT_REFRESH_SECS,
        }
    }
}

/// 校验并归一化菜单栏隐私模式值。
pub fn normalize_privacy_mode(mode: &str) -> String {
    match mode {
        "stealth" => "stealth".to_string(),
        "icon" => "icon".to_string(),
        _ => "off".to_string(),
    }
}

/// 应用共享状态：股票列表在内存中由 Mutex 保护，变更即写盘。
pub struct AppState {
    stocks: Mutex<Vec<Stock>>,
    file_path: PathBuf,
    settings_path: PathBuf,
    /// 是否在系统菜单栏显示实时行情（前端设置项联动，默认开启）。
    menubar_display: AtomicBool,
    /// 菜单栏显示模式："fixed" 固定单只 / "rotate" 轮转所有自选股。
    menubar_mode: Mutex<String>,
    /// 固定模式下显示哪只股票（symbol）；空表示自动选第一只持仓股。
    menubar_symbol: Mutex<String>,
    /// 菜单栏隐私模式："off" / "stealth" / "icon"。
    menubar_privacy: Mutex<String>,
    /// 主界面「隐藏金额」状态（开启时托盘汇总同步打码）。
    hide_amount: AtomicBool,
    /// 行情自动刷新间隔（秒）。
    refresh_secs: AtomicU64,
    /// 一次性强制拉取标记（菜单栏手动点击「立即刷新」或新增股票时置位）。
    force_refresh: AtomicBool,
    /// 轮转模式下的当前索引。
    rotate_index: Mutex<usize>,
    /// 通知菜单栏后台任务立刻重绘（无需等待下一个定时周期）。
    menubar_notify: Arc<Notify>,
}

impl AppState {
    /// 启动时读取本地文件构建状态；读取失败时使用空列表。
    pub fn new() -> Self {
        let file_path = data_file_path();
        let settings_path = settings_file_path();
        let ui = load_settings(&settings_path);
        let loaded = load_stocks(&file_path);
        // 首次启动（无本地文件）：写入一组默认自选股，避免界面空白。
        let (stocks, need_persist) = if loaded.is_empty() {
            (default_stocks(), true)
        } else {
            (loaded, false)
        };
        let state = Self {
            stocks: Mutex::new(stocks.clone()),
            file_path,
            settings_path,
            menubar_display: AtomicBool::new(ui.menubar_display),
            menubar_mode: Mutex::new(if ui.menubar_mode == "fixed" {
                "fixed".to_string()
            } else {
                "rotate".to_string()
            }),
            menubar_symbol: Mutex::new(ui.menubar_symbol),
            menubar_privacy: Mutex::new(normalize_privacy_mode(&ui.menubar_privacy)),
            hide_amount: AtomicBool::new(ui.hide_amount),
            refresh_secs: AtomicU64::new(normalize_refresh_secs(ui.refresh_secs)),
            force_refresh: AtomicBool::new(false),
            rotate_index: Mutex::new(0),
            menubar_notify: Arc::new(Notify::new()),
        };
        if need_persist {
            if let Err(e) = state.persist(&stocks) {
                warn!("写入默认股票列表失败: {}", e);
            }
        }
        state
    }

    /// 供后台托盘任务订阅即时重绘信号。
    pub fn menubar_notifier(&self) -> Arc<Notify> {
        Arc::clone(&self.menubar_notify)
    }

    /// 唤醒菜单栏后台任务立刻重绘标题与托盘菜单。
    pub fn notify_menubar(&self) {
        self.menubar_notify.notify_one();
    }

    /// 请求后台立刻强制拉取一次最新行情并更新菜单栏/托盘/前端（静默，不弹窗）。
    pub fn request_menubar_refresh(&self) {
        self.force_refresh.store(true, Ordering::SeqCst);
        self.notify_menubar();
    }

    /// 消费一次性强制刷新标记。
    pub fn take_force_refresh(&self) -> bool {
        self.force_refresh.swap(false, Ordering::SeqCst)
    }

    /// 返回股票列表副本。
    pub fn list_stocks(&self) -> Vec<Stock> {
        self.stocks
            .lock()
            .map(|stocks| stocks.clone())
            .unwrap_or_default()
    }

    /// 是否在菜单栏显示行情。
    pub fn menubar_display(&self) -> bool {
        self.menubar_display.load(Ordering::Relaxed)
    }

    /// 设置菜单栏行情显示开关并写盘。
    pub fn set_menubar_display(&self, enabled: bool) {
        self.menubar_display.store(enabled, Ordering::Relaxed);
        self.persist_settings();
        self.notify_menubar();
    }

    // ---------- 菜单栏显示模式（固定 / 轮转） ----------

    /// 当前显示模式："fixed" 或 "rotate"。
    pub fn menubar_mode(&self) -> String {
        self.menubar_mode
            .lock()
            .map(|m| m.clone())
            .unwrap_or_else(|_| "rotate".to_string())
    }

    /// 设置显示模式并写盘。
    pub fn set_menubar_mode(&self, mode: &str) {
        if let Ok(mut m) = self.menubar_mode.lock() {
            *m = if mode == "fixed" {
                "fixed".to_string()
            } else {
                "rotate".to_string()
            };
        }
        self.persist_settings();
        self.notify_menubar();
    }

    /// 固定模式下指定的股票 symbol（空 = 自动选第一只持仓股）。
    pub fn menubar_symbol(&self) -> String {
        self.menubar_symbol
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// 设置固定显示的股票 symbol 并写盘。
    pub fn set_menubar_symbol(&self, symbol: &str) {
        if let Ok(mut s) = self.menubar_symbol.lock() {
            *s = symbol.to_string();
        }
        self.persist_settings();
        self.notify_menubar();
    }

    // ---------- 菜单栏隐私模式（标准 / 隐蔽 / 仅图标） ----------

    /// 当前隐私模式："off" | "stealth" | "icon"。
    pub fn menubar_privacy(&self) -> String {
        self.menubar_privacy
            .lock()
            .map(|m| m.clone())
            .unwrap_or_else(|_| "off".to_string())
    }

    /// 设置菜单栏隐私模式并写盘。
    pub fn set_menubar_privacy(&self, mode: &str) -> String {
        let normalized = normalize_privacy_mode(mode);
        if let Ok(mut m) = self.menubar_privacy.lock() {
            *m = normalized.clone();
        }
        self.persist_settings();
        self.notify_menubar();
        normalized
    }

    /// 托盘一键切换隐私模式：标准 → 隐蔽；隐蔽或纯图标 → 标准。
    pub fn toggle_menubar_privacy(&self) -> String {
        let next = if self.menubar_privacy() == "off" {
            "stealth"
        } else {
            "off"
        };
        self.set_menubar_privacy(next)
    }

    /// 主界面「隐藏金额」开关状态。
    pub fn hide_amount(&self) -> bool {
        self.hide_amount.load(Ordering::Relaxed)
    }

    /// 同步主界面「隐藏金额」状态并写盘。
    pub fn set_hide_amount(&self, hidden: bool) {
        self.hide_amount.store(hidden, Ordering::Relaxed);
        self.persist_settings();
        self.notify_menubar();
    }

    /// 自动刷新间隔（秒）。
    pub fn refresh_secs(&self) -> u64 {
        normalize_refresh_secs(self.refresh_secs.load(Ordering::Relaxed))
    }

    /// 设置自动刷新间隔（3～300 秒）并写盘，立即通知菜单栏后台任务切换周期。
    pub fn set_refresh_secs(&self, secs: u64) -> u64 {
        let normalized = normalize_refresh_secs(secs);
        self.refresh_secs.store(normalized, Ordering::Relaxed);
        self.persist_settings();
        self.notify_menubar();
        normalized
    }

    /// 将当前菜单栏/隐私偏好原子写入 `settings.json`。
    fn persist_settings(&self) {
        let snapshot = UiSettings {
            menubar_display: self.menubar_display(),
            menubar_mode: self.menubar_mode(),
            menubar_symbol: self.menubar_symbol(),
            menubar_privacy: self.menubar_privacy(),
            hide_amount: self.hide_amount(),
            refresh_secs: self.refresh_secs(),
        };
        if let Some(dir) = self.settings_path.parent() {
            if let Err(e) = fs::create_dir_all(dir) {
                warn!("创建偏好目录失败: {}", e);
                return;
            }
        }
        let Ok(json) = serde_json::to_string_pretty(&snapshot) else {
            return;
        };
        let tmp = self.settings_path.with_extension("json.tmp");
        if fs::write(&tmp, json.as_bytes()).is_ok() {
            let _ = fs::rename(&tmp, &self.settings_path);
        }
    }

    /// 轮转模式下取下一只股票的索引（自增并回绕）。
    pub fn next_rotate_index(&self, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        if let Ok(mut idx) = self.rotate_index.lock() {
            let current = *idx % len;
            *idx = (*idx + 1) % len;
            current
        } else {
            0
        }
    }

    /// 轮转模式下查看当前正在展示的索引（不推进，用于隐私/设置即时重绘）。
    pub fn current_rotate_index(&self, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        if let Ok(idx) = self.rotate_index.lock() {
            if *idx == 0 {
                0
            } else {
                (*idx - 1) % len
            }
        } else {
            0
        }
    }

    /// 添加股票；symbol 重复时返回错误。
    pub fn add_stock(&self, stock: Stock) -> Result<(), String> {
        let mut stocks = self.lock()?;
        if stocks.iter().any(|item| item.symbol == stock.symbol) {
            return Err(format!("股票 {} 已在列表中", stock.symbol));
        }
        stocks.push(stock);
        let res = self.persist(&stocks);
        drop(stocks);
        if res.is_ok() {
            self.request_menubar_refresh();
        }
        res
    }

    /// 按 symbol 删除股票。
    pub fn remove_stock(&self, symbol: &str) -> Result<(), String> {
        let mut stocks = self.lock()?;
        let before = stocks.len();
        stocks.retain(|item| item.symbol != symbol);
        if stocks.len() == before {
            return Err(format!("未找到股票 {}", symbol));
        }
        let res = self.persist(&stocks);
        drop(stocks);
        if res.is_ok() {
            self.notify_menubar();
        }
        res
    }

    /// 更新指定股票的成本与股数。
    pub fn update_stock(&self, symbol: &str, cost: f64, shares: f64) -> Result<(), String> {
        let mut stocks = self.lock()?;
        let stock = stocks
            .iter_mut()
            .find(|item| item.symbol == symbol)
            .ok_or_else(|| format!("未找到股票 {}", symbol))?;
        stock.cost = cost;
        stock.shares = shares;
        let res = self.persist(&stocks);
        drop(stocks);
        if res.is_ok() {
            self.notify_menubar();
        }
        res
    }

    fn lock(&self) -> Result<MutexGuard<'_, Vec<Stock>>, String> {
        self.stocks
            .lock()
            .map_err(|_| "股票列表状态锁已被污染".to_string())
    }

    /// 写盘：先轮换备份，再写临时文件并原子替换，避免写坏主文件。
    fn persist(&self, stocks: &[Stock]) -> Result<(), String> {
        let dir = self
            .file_path
            .parent()
            .ok_or_else(|| "无法解析数据目录".to_string())?;
        fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
        rotate_backups(&self.file_path)?;

        let json = serde_json::to_string_pretty(stocks)
            .map_err(|e| format!("序列化股票列表失败: {e}"))?;
        let tmp_path = self.file_path.with_extension("json.tmp");
        let mut file = fs::File::create(&tmp_path).map_err(|e| format!("创建临时文件失败: {e}"))?;
        file.write_all(json.as_bytes())
            .map_err(|e| format!("写入股票列表失败: {e}"))?;
        file.sync_all().map_err(|e| format!("同步股票列表失败: {e}"))?;
        drop(file);
        fs::rename(&tmp_path, &self.file_path)
            .map_err(|e| format!("替换股票列表文件失败: {e}"))?;
        Ok(())
    }
}

/// macOS 数据目录：`~/Library/Application Support/Stockbar-Studio/stocks.json`。
fn data_file_path() -> PathBuf {
    app_data_dir().join("stocks.json")
}

/// 偏好设置文件：`~/Library/Application Support/Stockbar-Studio/settings.json`。
fn settings_file_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

fn app_data_dir() -> PathBuf {
    let base = dirs::data_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Library/Application Support")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Stockbar-Studio")
}

fn load_settings(path: &Path) -> UiSettings {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<UiSettings>(&text).ok())
        .unwrap_or_default()
}

fn backup_path(path: &Path, index: usize) -> PathBuf {
    PathBuf::from(format!("{}.bak.{}", path.to_string_lossy(), index))
}

/// `.bak.1` 为最新，文件依次后移到 `.bak.10`，超出部分丢弃。
fn rotate_backups(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let oldest = backup_path(path, MAX_BACKUPS);
    if oldest.exists() {
        fs::remove_file(&oldest).map_err(|e| format!("清理旧备份失败: {e}"))?;
    }
    for i in (1..MAX_BACKUPS).rev() {
        let src = backup_path(path, i);
        if src.exists() {
            fs::rename(&src, backup_path(path, i + 1))
                .map_err(|e| format!("轮换备份失败: {e}"))?;
        }
    }
    fs::copy(path, backup_path(path, 1)).map_err(|e| format!("创建备份失败: {e}"))?;
    Ok(())
}

/// 主文件损坏时依次尝试最近备份。
fn load_stocks(path: &Path) -> Vec<Stock> {
    let mut candidates = vec![path.to_path_buf()];
    candidates.extend((1..=MAX_BACKUPS).map(|i| backup_path(path, i)));
    for candidate in candidates {
        if !candidate.exists() {
            continue;
        }
        match fs::read_to_string(&candidate)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<Stock>>(&text).ok())
        {
            Some(stocks) => return stocks,
            None => warn!("股票数据不可用，尝试下一个备份: {}", candidate.display()),
        }
    }
    Vec::new()
}

/// 首次启动的默认自选股（覆盖 A股 / 港股 / 美股，含示例持仓便于看到收益效果）。
fn default_stocks() -> Vec<Stock> {
    let items = [
        ("sh513130", "恒生科技ETF华泰柏瑞", "CN", 0.42, 65000.0),
        ("hk03690", "美团-W", "HK", 58.2, 1200.0),
        ("us_aapl", "苹果", "US", 195.5, 80.0),
        ("us_nvda", "英伟达", "US", 102.3, 150.0),
        ("us_tsm", "台积电", "US", 0.0, 0.0),
        ("us_tsla", "特斯拉", "US", 265.0, 60.0),
        ("us_msft", "微软", "US", 380.0, 40.0),
    ];
    let to_market = |s: &str| match s {
        "CN" => Market::CN,
        "HK" => Market::HK,
        _ => Market::US,
    };
    items
        .iter()
        .map(|(symbol, name, market, cost, shares)| Stock {
            id: (*symbol).to_string(),
            symbol: (*symbol).to_string(),
            name: (*name).to_string(),
            market: to_market(market),
            cost: *cost,
            shares: *shares,
        })
        .collect()
}
