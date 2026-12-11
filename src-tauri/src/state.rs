//! 自选股列表的内存状态与本地 JSON 持久化（含滚动备份）。

use crate::models::{Market, Stock};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use tracing::warn;

/// 最多保留 10 份滚动备份。
const MAX_BACKUPS: usize = 10;

/// 应用共享状态：股票列表在内存中由 Mutex 保护，变更即写盘。
pub struct AppState {
    stocks: Mutex<Vec<Stock>>,
    file_path: PathBuf,
    /// 是否在系统菜单栏显示实时行情（前端设置项联动，默认开启）。
    menubar_display: AtomicBool,
    /// 菜单栏显示模式："fixed" 固定单只 / "rotate" 轮转所有自选股。
    menubar_mode: Mutex<String>,
    /// 固定模式下显示哪只股票（symbol）；空表示自动选第一只持仓股。
    menubar_symbol: Mutex<String>,
    /// 轮转模式下的当前索引。
    rotate_index: Mutex<usize>,
}

impl AppState {
    /// 启动时读取本地文件构建状态；读取失败时使用空列表。
    pub fn new() -> Self {
        let file_path = data_file_path();
        let loaded = load_stocks(&file_path);
        // 首次启动（无本地文件）：写入一组默认自选股，避免界面空白。
        let stocks = if loaded.is_empty() {
            let defaults = default_stocks();
            let state = Self {
                stocks: Mutex::new(defaults.clone()),
                file_path,
                menubar_display: AtomicBool::new(true),
                menubar_mode: Mutex::new("rotate".to_string()),
                menubar_symbol: Mutex::new(String::new()),
                rotate_index: Mutex::new(0),
            };
            if let Err(e) = state.persist(&defaults) {
                warn!("写入默认股票列表失败: {}", e);
            }
            return state;
        } else {
            loaded
        };
        Self {
            stocks: Mutex::new(stocks),
            file_path,
            menubar_display: AtomicBool::new(true),
            menubar_mode: Mutex::new("rotate".to_string()),
            menubar_symbol: Mutex::new(String::new()),
            rotate_index: Mutex::new(0),
        }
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

    /// 设置菜单栏行情显示开关。
    pub fn set_menubar_display(&self, enabled: bool) {
        self.menubar_display.store(enabled, Ordering::Relaxed);
    }

    // ---------- 菜单栏显示模式（固定 / 轮转） ----------

    /// 当前显示模式："fixed" 或 "rotate"。
    pub fn menubar_mode(&self) -> String {
        self.menubar_mode
            .lock()
            .map(|m| m.clone())
            .unwrap_or_else(|_| "rotate".to_string())
    }

    /// 设置显示模式。
    pub fn set_menubar_mode(&self, mode: &str) {
        if let Ok(mut m) = self.menubar_mode.lock() {
            *m = if mode == "fixed" { "fixed".to_string() } else { "rotate".to_string() };
        }
    }

    /// 固定模式下指定的股票 symbol（空 = 自动选第一只持仓股）。
    pub fn menubar_symbol(&self) -> String {
        self.menubar_symbol
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// 设置固定显示的股票 symbol。
    pub fn set_menubar_symbol(&self, symbol: &str) {
        if let Ok(mut s) = self.menubar_symbol.lock() {
            *s = symbol.to_string();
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

    /// 添加股票；symbol 重复时返回错误。
    pub fn add_stock(&self, stock: Stock) -> Result<(), String> {
        let mut stocks = self.lock()?;
        if stocks.iter().any(|item| item.symbol == stock.symbol) {
            return Err(format!("股票 {} 已在列表中", stock.symbol));
        }
        stocks.push(stock);
        self.persist(&stocks)
    }

    /// 按 symbol 删除股票。
    pub fn remove_stock(&self, symbol: &str) -> Result<(), String> {
        let mut stocks = self.lock()?;
        let before = stocks.len();
        stocks.retain(|item| item.symbol != symbol);
        if stocks.len() == before {
            return Err(format!("未找到股票 {}", symbol));
        }
        self.persist(&stocks)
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
        self.persist(&stocks)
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
    let base = dirs::data_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Library/Application Support")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Stockbar-Studio").join("stocks.json")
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
