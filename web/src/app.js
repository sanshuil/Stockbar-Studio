/* ============================================================
   Stockbar Studio — 前端交互逻辑
   数据源：Tauri IPC（生产）/ Mock 数据（Web 预览）
   ============================================================ */
// 用 IIFE 包裹：避免顶层 const 与 Tauri WebView 全局属性（如 isTauri）冲突导致整个脚本解析失败
(function () {
'use strict';

// 是否运行在 Tauri 环境
const isTauri = typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__;
// 标记环境：桌面版隐藏模拟菜单栏（真 app 有系统菜单栏）；
// Web 预览（官网 demo）同样不显示假 Finder 菜单栏，直接展示 App 浮窗。
document.documentElement.setAttribute('data-env', isTauri ? 'desktop' : 'web');

// ---------- Tauri IPC 适配层 ----------
// 用 Tauri 2 内置的 __TAURI_INTERNALS__.invoke，无需 npm 包（web 是纯静态页面）。
// 生产环境调用 Rust commands；纯 Web 预览下返回 null，走 mock 数据。
function tauriInvoke(cmd, args) {
  const internals = window.__TAURI_INTERNALS__;
  if (!internals || typeof internals.invoke !== 'function') {
    throw new Error('Tauri IPC 不可用');
  }
  return internals.invoke(cmd, args || {});
}

const api = {
  async listStocks() {
    if (!isTauri) return null;
    return tauriInvoke('list_stocks');
  },
  async fetchQuotes(stocks) {
    if (!isTauri) return null;
    // 前端 stock 结构映射到 Rust Stock（含 id 字段）
    const payload = stocks.map(s => ({
      id: s.symbol, name: s.name, market: s.market,
      symbol: s.symbol, cost: s.cost || 0, shares: s.shares || 0,
    }));
    return tauriInvoke('fetch_quotes', { stocks: payload });
  },
  async fetchChart(symbol, market) {
    if (!isTauri) return null;
    return tauriInvoke('fetch_chart', { symbol, market: market === 'cn' ? 'cn' : market === 'hk' ? 'hk' : 'us' });
  },
  async searchStocks(keyword) {
    if (!isTauri) return null;
    return tauriInvoke('search_stocks', { keyword });
  },
  async addStock(s, cost = 0, shares = 0) {
    if (!isTauri) return null;
    return tauriInvoke('add_stock', { symbol: s.symbol, name: s.name, market: s.market === 'cn' ? 'cn' : s.market === 'hk' ? 'hk' : 'us', cost, shares });
  },
  async updateStock(symbol, cost, shares) {
    if (!isTauri) return null;
    return tauriInvoke('update_stock', { symbol, cost, shares });
  },
  async fetchRates() {
    if (!isTauri) return null;
    return tauriInvoke('fetch_rates');
  },
  async setMenubarDisplay(enabled) {
    if (!isTauri) return null;
    return tauriInvoke('set_menubar_display', { enabled });
  },
  async setWindowMode(mode) {
    if (!isTauri) return null;
    return tauriInvoke('set_window_mode', { mode });
  },
  async setMenubarMode(mode, symbol) {
    if (!isTauri) return null;
    await tauriInvoke('set_menubar_mode', { mode });
    return tauriInvoke('set_menubar_symbol', { symbol: symbol || '' });
  },
  async setMenubarPrivacy(mode) {
    if (!isTauri) return null;
    return tauriInvoke('set_menubar_privacy', { mode });
  },
  async setHideAmount(hidden) {
    if (!isTauri) return null;
    return tauriInvoke('set_hide_amount', { hidden: !!hidden });
  },
  async setRefreshInterval(secs) {
    if (!isTauri) return null;
    return tauriInvoke('set_refresh_interval', { secs: Number(secs) || 10 });
  },
  async getMenubarSettings() {
    if (!isTauri) return null;
    const [display, mode, symbol, privacy, hideAmount, refreshSecs] = await Promise.all([
      tauriInvoke('get_menubar_display'),
      tauriInvoke('get_menubar_mode'),
      tauriInvoke('get_menubar_symbol'),
      tauriInvoke('get_menubar_privacy'),
      tauriInvoke('get_hide_amount'),
      tauriInvoke('get_refresh_interval'),
    ]);
    return { display, mode, symbol, privacy, hideAmount, refreshSecs };
  },
  async getAppVersion() {
    if (!isTauri) return 'web-preview';
    return tauriInvoke('get_app_version');
  },
  async getEtfBoard() {
    if (!isTauri) return null;
    return tauriInvoke('get_etf_board');
  },
};

// 用后端行情合并到前端股票列表（保留持仓信息）
const quotesCache = [];
function mergeQuotes(quotes) {
  if (!quotes || !quotes.length) return false;
  quotesCache.splice(0, quotesCache.length, ...quotes);
  const map = new Map(quotes.map(q => [q.symbol, q]));
  let changed = false;
  state.stocks.forEach(s => {
    const q = map.get(s.symbol);
    if (q) {
      s.price = q.price;
      s.change = q.change_percent;
      // 盘前/盘后/夜盘行情：有则更新，无则清空（避免盘中残留旧盘外价）
      s.session = q.session || '';
      s.session_price = q.session_price ?? null;
      s.session_change = q.session_change ?? null;
      changed = true;
    }
  });
  return changed;
}

// ---------- Mock 数据（复刻原版截图 + 扩展示例） ----------
const MOCK_STOCKS = [
  { symbol: 'sh513130', name: '恒生科技ETF华泰柏瑞', market: 'cn', price: 0.649, change: 0.15, cost: 0.42, shares: 65000, session: '' },
  { symbol: 'hk03690', name: '美团-W', market: 'hk', price: 80.35, change: 0.44, cost: 58.2, shares: 1200, session: '' },
  { symbol: 'us_rklb', name: 'RKLB', market: 'us', price: 78.59, change: 10.21, cost: 0, shares: 0, session: '夜盘 74.75  -4.89%' },
  { symbol: 'us_tsm', name: '台积电', market: 'us', price: 345.98, change: 1.98, cost: 0, shares: 0, session: '夜盘 346.20  +0.06%' },
  { symbol: 'us_aapl', name: '苹果', market: 'us', price: 228.20, change: 1.84, cost: 195.5, shares: 80, session: '夜盘 229.10  +0.39%' },
  { symbol: 'us_nvda', name: '英伟达', market: 'us', price: 138.85, change: 3.42, cost: 102.3, shares: 150, session: '夜盘 139.60  +0.54%' },
  { symbol: 'us_msft', name: '微软', market: 'us', price: 428.90, change: -0.62, cost: 380.0, shares: 40, session: '夜盘 428.20  -0.16%' },
  { symbol: 'us_tsla', name: '特斯拉', market: 'us', price: 248.50, change: -2.13, cost: 265.0, shares: 60, session: '夜盘 247.80  -0.28%' },
  { symbol: 'us_amzn', name: '亚马逊', market: 'us', price: 186.34, change: 0.91, cost: 170.0, shares: 55, session: '夜盘 186.90  +0.30%' },
  { symbol: 'us_googl', name: '谷歌', market: 'us', price: 172.15, change: 1.25, cost: 150.0, shares: 70, session: '夜盘 172.80  +0.38%' },
  { symbol: 'us_meta', name: 'Meta', market: 'us', price: 512.40, change: -0.35, cost: 480.0, shares: 25, session: '夜盘 511.90  -0.10%' },
  { symbol: 'us_amd', name: 'AMD', market: 'us', price: 158.20, change: 2.86, cost: 140.0, shares: 90, session: '夜盘 159.10  +0.57%' },
  { symbol: 'us_pltr', name: 'Palantir', market: 'us', price: 42.80, change: 4.17, cost: 30.0, shares: 200, session: '夜盘 43.10  +0.70%' },
  { symbol: 'us_coin', name: 'Coinbase', market: 'us', price: 198.60, change: -3.24, cost: 210.0, shares: 30, session: '夜盘 197.90  -0.35%' },
  { symbol: 'us_smci', name: 'Super Micro', market: 'us', price: 36.45, change: 5.63, cost: 40.0, shares: 100, session: '夜盘 36.80  +0.96%' },
];

const MARKET_LABEL = { cn: 'A股', hk: '港股', us: '美股' };
const MARKET_COLOR = { cn: '#ff6b6b', hk: '#f0a742', us: '#5b8def' };
// 各市场本币符号
const MARKET_CURRENCY = { cn: '¥', hk: 'HK$', us: '$' };
// 默认汇率（后端拉取前用此兜底，实测值 2026-12-11）
const DEFAULT_RATES = { usd_cny: 6.68, hkd_cny: 0.853, updated_at: '' };

const state = {
  stocks: [...MOCK_STOCKS],
  filter: 'all',
  sortByChange: false,
  colorTheme: localStorage.getItem('sb-color') || 'cn',
  theme: localStorage.getItem('sb-theme') || 'dark',
  rates: { ...DEFAULT_RATES },
  currencyMode: localStorage.getItem('sb-currency') || 'cny', // cny = 统一换算人民币；local = 本币显示
  menuMode: localStorage.getItem('sb-menu-mode') || 'rotate', // fixed = 固定单只；rotate = 轮转
  menuSymbol: '', // 固定模式下选中的股票 symbol
  menuPrivacy: localStorage.getItem('sb-menu-privacy') || 'off', // off = 标准；stealth = 隐蔽；icon = 纯图标
  viewMode: localStorage.getItem('sb-view') || 'compact', // 默认简洁：菜单栏点开就是快速瞄一眼；detail = 详细工作台
  chartStats: null, // 当前个股真实分时统计：今开/最高/最低/均价/昨收/振幅
  chartPts: [],     // 当前个股分时点（用于分享卡片内嵌走势图）
};

const $ = (sel) => document.querySelector(sel);
const $$ = (sel) => Array.from(document.querySelectorAll(sel));

// ---------- 涨跌配色 & 汇率换算 ----------
function pnlClass(v) { return v >= 0 ? 'up' : 'down'; }
function fmtMoney(v, sign = false, symbol = '¥') {
  const s = Math.abs(v).toLocaleString('zh-CN', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  return (sign ? (v >= 0 ? '+' : '-') : (v < 0 ? '-' : '')) + symbol + ' ' + s;
}
function fmtChange(v) { return (v >= 0 ? '+' : '') + v.toFixed(2) + '%'; }
// 智能价格：低价股（<1）保留 3 位小数，避免 0.649 被显示成 0.65
function fmtPrice(v) { return v < 1 ? v.toFixed(3) : v.toFixed(2); }

// 时段徽章：盘前/盘中/盘后/夜盘 用颜色区分，一眼看清当前处于哪个时段
function sessionBadge(text) {
  const colors = { '盘前': '#5b8def', '盘中': '#34d399', '盘后': '#9d6cf0', '夜盘': '#f0a742' };
  let label = text.trim();
  let rest = '';
  for (const k of Object.keys(colors)) {
    if (label.startsWith(k)) { rest = label.slice(k.length).trim(); label = k; break; }
  }
  const color = colors[label] || 'var(--text-3)';
  return `<span class="session-badge" style="color:${color}"><i style="background:${color}"></i>${label}</span><span class="session-rest">${rest}</span>`;
}

// 把某市场的本币金额换算成人民币（cny 模式用）
function toCNY(amount, market) {
  if (market === 'us') return amount * state.rates.usd_cny;
  if (market === 'hk') return amount * state.rates.hkd_cny;
  return amount; // A股本身就是人民币
}
// 按当前显示模式，返回带正确币种符号的金额字符串
function fmtStockMoney(amount, market, sign = false) {
  if (state.currencyMode === 'cny') {
    return fmtMoney(toCNY(amount, market), sign, '¥');
  }
  return fmtMoney(amount, sign, MARKET_CURRENCY[market]);
}

// ---------- 迷你走势 sparkline ----------
function sparkPoints(seed, up) {
  let x = seed * 9301 + 49297;
  const rand = () => { x = (x * 9301 + 49297) % 233280; return x / 233280; };
  const pts = [];
  let v = 50;
  for (let i = 0; i < 24; i++) {
    v += (rand() - (up ? 0.42 : 0.58)) * 9;
    v = Math.max(8, Math.min(92, v));
    pts.push(v);
  }
  // 强制趋势方向
  pts[23] = up ? 82 : 18;
  return pts;
}
function sparkSVG(seed, up) {
  const pts = sparkPoints(seed, up);
  const w = 62, h = 22;
  const d = pts.map((p, i) => `${i === 0 ? 'M' : 'L'} ${(i / (pts.length - 1) * w).toFixed(1)} ${(h - p / 100 * h).toFixed(1)}`).join(' ');
  const color = up ? 'var(--up)' : 'var(--down)';
  return `<svg class="sparkline" viewBox="0 0 ${w} ${h}"><path d="${d}" fill="none" stroke="${color}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" opacity=".85"/></svg>`;
}

// ---------- 渲染股票列表 ----------
function renderList() {
  const list = $('#stockList');
  let stocks = state.stocks.filter(s => state.filter === 'all' || s.market === state.filter);
  if (state.sortByChange) stocks = [...stocks].sort((a, b) => b.change - a.change);

  const groups = { cn: [], hk: [], us: [] };
  stocks.forEach(s => groups[s.market].push(s));

  let html = '';
  for (const m of ['cn', 'hk', 'us']) {
    if (!groups[m].length) continue;
    html += `<div class="group-head"><span class="g-market ${m}"></span>${MARKET_LABEL[m]}<span class="g-count">${groups[m].length}</span></div>`;
    groups[m].forEach((s, i) => {
      // 盘前/盘后/夜盘有实时价时，行内优先展示盘外价与涨跌（点击仍可进 K 线看全程）
      const inExt = !!(s.session_price && s.session_change !== null && s.session_change !== undefined);
      const rowPrice = inExt ? s.session_price : s.price;
      const rowChange = inExt ? s.session_change : s.change;
      const up = rowChange >= 0;
      // 日盈亏必须保留涨跌符号：昨收 = 现价 /(1+涨跌幅)，当日变动 = 现价 - 昨收
      const dayPnl = s.cost && s.shares ? rowPrice * rowChange / (100 + rowChange) * s.shares : 0;
      const floatPnl = s.cost && s.shares ? (rowPrice - s.cost) * s.shares : 0;
      let pnlText = '';
      if (s.cost && s.shares) {
        pnlText = `浮${fmtStockMoney(floatPnl, s.market, true)}  今${fmtStockMoney(dayPnl, s.market, true)}`;
      } else {
        pnlText = '未持仓';
      }
      html += `
        <div class="stock-row ${up ? '' : 'is-down'} ${s.cost && s.shares ? 'has-position' : ''}" data-symbol="${s.symbol}">
          <div class="stock-name">${s.name}</div>
          <div class="stock-price ${pnlClass(rowChange)}" data-amount>${fmtPrice(rowPrice)}</div>
          <div class="stock-code">${s.symbol}</div>
          <div class="stock-change ${pnlClass(rowChange)}">${fmtChange(rowChange)}</div>
          <div class="stock-pnl ${s.cost && s.shares ? pnlClass(floatPnl) : ''}" data-amount>${pnlText}</div>
          <div class="stock-session">${s.session ? sessionBadge(s.session) : ''}</div>
          <button class="edit-pos-btn" data-edit="${s.symbol}" title="管理持仓（成本价 / 股数）" aria-label="管理持仓">${s.cost && s.shares ? '持仓' : '录入'}</button>
        </div>`;
    });
  }
  list.innerHTML = html || '<div style="text-align:center;color:var(--text-3);font-size:12px;padding:40px 0">暂无股票，点击添加～</div>';

  $$('.stock-row').forEach(row => {
    row.addEventListener('click', (e) => {
      // 点铅笔按钮时只打开持仓编辑，不触发图表
      if (e.target.closest('.edit-pos-btn')) return;
      const s = state.stocks.find(x => x.symbol === row.dataset.symbol);
      if (s) openChart(s);
    });
  });
  $$('.edit-pos-btn').forEach(btn => btn.addEventListener('click', (e) => {
    e.stopPropagation();
    const s = state.stocks.find(x => x.symbol === btn.dataset.edit);
    if (s) openPosition(s);
  }));
  applyPrivacy();
}

// ---------- 汇总计算（统一换算成人民币，跨市场才可相加） ----------
function renderSummary() {
  let day = 0, float = 0, mv = 0;
  state.stocks.forEach(s => {
    if (s.cost && s.shares) {
      // 先把本币金额换算成人民币，再跨市场汇总
      day += toCNY(s.price * s.change / (100 + s.change) * s.shares, s.market);
      float += toCNY((s.price - s.cost) * s.shares, s.market);
      mv += toCNY(s.price * s.shares, s.market);
    }
  });
  // 比例口径：今日涨跌率 = 日盈亏 / 昨收市值；总收益率 = 浮盈 / 成本市值
  let prevMv = 0, costMv = 0;
  state.stocks.forEach(s => {
    if (s.cost && s.shares) {
      const prev = s.price / (1 + s.change / 100);
      prevMv += toCNY(prev * s.shares, s.market);
      costMv += toCNY(s.cost * s.shares, s.market);
    }
  });
  const dayPct = prevMv > 0 ? day / prevMv * 100 : 0;
  const totalPct = costMv > 0 ? float / costMv * 100 : 0;
  const dayEl = $('#dayPnl');
  if (dayEl) {
    dayEl.textContent = fmtMoney(day, true, '¥');
    dayEl.className = 's-value ' + pnlClass(day);
    const badge = $('#dayPct');
    if (badge) {
      badge.textContent = fmtChange(dayPct);
      badge.className = 's-pct ' + pnlClass(dayPct);
    }
  }
  const totalBadge = $('#totalPct');
  if (totalBadge) {
    totalBadge.textContent = fmtChange(totalPct);
    totalBadge.className = 'summary-total-pct ' + pnlClass(totalPct);
  }
  $('#floatPnl').textContent = fmtMoney(float, true, '¥');
  $('#floatPnl').className = 's-value ' + pnlClass(float);
  $('#marketValue').textContent = fmtMoney(mv, false, '¥');
  // 总资产口径与后端 PortfolioSummary 一致（暂无现金账本，按持仓市值计算）
  $('#summaryTotal').textContent = fmtMoney(mv, false, '¥');
  // 动态计算各市场 tab 计数（与实际股票列表严格一致）
  const counts = {
    all: state.stocks.length,
    cn: state.stocks.filter(s => s.market === 'cn').length,
    hk: state.stocks.filter(s => s.market === 'hk').length,
    us: state.stocks.filter(s => s.market === 'us').length,
  };
  $('#countAll').textContent = counts.all;
  $('#countCn').textContent = counts.cn;
  $('#countHk').textContent = counts.hk;
  $('#countUs').textContent = counts.us;
  // 汇率信息标注
  const rateEl = $('#rateInfo');
  if (rateEl) {
    rateEl.textContent = `汇率 $${state.rates.usd_cny.toFixed(3)} / HK$${state.rates.hkd_cny.toFixed(3)}`;
  }
  // 更新菜单栏
  const top = state.stocks.find(s => s.market === 'us') || state.stocks[0];
  if (top) {
    $('#menuBarTicker').innerHTML = `🐂 ${top.name} <em class="${pnlClass(top.change)}">${fmtChange(top.change)}</em>`;
  }
  applyPrivacy();

  // ---- 详细模式 widget 数据 ----
  const total = mv;
  if ($('#detailTotal')) $('#detailTotal').textContent = '¥' + Math.round(total).toLocaleString('zh-CN');
  if ($('#detailDay')) { $('#detailDay').textContent = fmtMoney(day, true, '¥').replace('¥ ', '¥'); $('#detailDay').className = pnlClass(day); }
  if ($('#detailFloat')) { $('#detailFloat').textContent = fmtMoney(float, true, '¥').replace('¥ ', '¥'); $('#detailFloat').className = pnlClass(float); }
  if ($('#detailRate')) { const r = mv > 0 ? float / (mv - float) * 100 : 0; $('#detailRate').textContent = fmtChange(r); $('#detailRate').className = pnlClass(r); }

  // 市场分布（按市值占比）
  const mvByMarket = { cn: 0, hk: 0, us: 0 };
  state.stocks.forEach(s => { if (s.cost && s.shares) mvByMarket[s.market] += toCNY(s.price * s.shares, s.market); });
  const distEl = $('#marketDist');
  if (distEl) {
    const sum = mvByMarket.cn + mvByMarket.hk + mvByMarket.us || 1;
    distEl.innerHTML = [['cn','A股'],['hk','港股'],['us','美股']].map(([k,label]) => {
      const pct = Math.round(mvByMarket[k] / sum * 100);
      return `<div><span>${label}</span><div class="dist-bar"><i style="width:${pct}%"></i></div><b>${pct}%</b></div>`;
    }).join('');
  }

  // 盈亏贡献 Top3（按浮盈排序）
  const rankEl = $('#pnlRank');
  if (rankEl) {
    const ranked = state.stocks
      .filter(s => s.cost && s.shares)
      .map(s => ({ name: s.name, pnl: toCNY((s.price - s.cost) * s.shares, s.market) }))
      .sort((a, b) => b.pnl - a.pnl)
      .slice(0, 3);
    rankEl.innerHTML = ranked.length
      ? ranked.map(x => `<div><span>${x.name}</span><b class="${pnlClass(x.pnl)}">${x.pnl >= 0 ? '+' : '-'}¥${Math.abs(x.pnl / 1000).toFixed(1)}k</b></div>`).join('')
      : '<div><span>暂无持仓</span></div>';
  }
}

// 拉取实时汇率并刷新显示
async function refreshRates() {
  try {
    const r = await api.fetchRates();
    if (r && r.usd_cny > 0 && r.hkd_cny > 0) {
      state.rates = { usd_cny: r.usd_cny, hkd_cny: r.hkd_cny, updated_at: r.updated_at || '' };
    }
  } catch (e) { /* 用默认汇率兜底 */ }
  renderList(); renderSummary();
}

function refreshTime() {
  const now = new Date();
  const t = now.toLocaleTimeString('zh-CN', { hour12: false });
  $('#updateTime').textContent = '更新于 ' + t;
  const days = ['周日','周一','周二','周三','周四','周五','周六'];
  $('#mbClock').textContent = `${days[now.getDay()]} ${String(now.getHours()).padStart(2,'0')}:${String(now.getMinutes()).padStart(2,'0')}`;
}

// ---------- 图表 ----------
function genChartData(seed, up) {
  let x = seed * 7919 + 104729;
  const rand = () => { x = (x * 48271) % 2147483647; return x / 2147483647; };
  const pts = [];
  let v = 100;
  for (let i = 0; i < 120; i++) {
    v += (rand() - (up ? 0.47 : 0.53)) * 0.6;
    pts.push({ price: v, avg: 100 + (v - 100) * 0.6 });
  }
  return pts;
}

// K 线弹层头部：盘前/盘后/夜盘有价时优先显示盘外价与涨跌，并标注当前时段
function updateChartHeader(s) {
  if (!s) return;
  $('#chartTitle').innerHTML = `${s.name} <span class="chart-code">${s.symbol}</span>`;
  const inExtended = !!(s.session_price && s.session_change !== null && s.session_change !== undefined);
  const price = inExtended ? s.session_price : s.price;
  const chg = inExtended ? s.session_change : s.change;
  const priceEl = $('#chartPrice'), changeEl = $('#chartChange');
  if (priceEl) {
    priceEl.textContent = fmtPrice(price);
    priceEl.className = 'chart-price ' + (inExtended ? pnlClass(chg) : '');
    priceEl.dataset.amount = '';
  }
  if (changeEl) {
    changeEl.textContent = fmtChange(chg);
    changeEl.className = 'chart-change ' + pnlClass(chg);
  }
  const badge = $('#chartExtBadge');
  if (badge) {
    if (inExtended) {
      const label = (s.session || '').split(' ')[0] || '盘外';
      badge.textContent = `${label}实时`;
      badge.className = 'chart-ext-badge';
      badge.removeAttribute('hidden');
    } else {
      badge.setAttribute('hidden', '');
    }
  }
  const today = new Date().toLocaleDateString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' });
  if ($('#chartDate')) $('#chartDate').textContent = today;
  if ($('#chartSession')) {
    $('#chartSession').textContent = s.market === 'us'
      ? '夜盘 21:00–04:00 · 盘前 04:00–09:30 · 盘中 09:30–16:00 · 盘后 16:00–20:00 · 休市 20:00–21:00 (ET，23/5)'
      : (s.market === 'cn' ? '交易时段 · 09:30 – 15:00' : '交易时段 · 09:30 – 16:00');
  }
}

async function openChart(s) {
  state.chartStock = s;
  openModal('chartModal');
  updateChartHeader(s);
  applyPrivacy();

  // 优先拉取后端真实分时数据；Web 预览或接口失败时使用演示数据
  let pts = null;
  try {
    const real = await api.fetchChart(s.symbol, s.market);
    if (real && real.length) {
      pts = real.map(p => ({ price: p.price, avg: p.avg_price, time: p.time }));
    }
  } catch (e) { /* 回退到演示数据 */ }
  let isDemo = false;
  if (!pts) {
    isDemo = isTauri;
    pts = genChartData(s.symbol.length * 13, s.change >= 0);
  }

  state.chartPts = pts;
  // 弹层可能已被关闭，避免无效绘制
  if (!$('#chartModal').classList.contains('open')) return;
  const effChange = (s.session_change !== null && s.session_change !== undefined) ? s.session_change : s.change;
  drawChart(pts, effChange >= 0, s.market);

  const prices = pts.map(p => p.price);
  const rawHigh = Math.max(...prices), rawLow = Math.min(...prices), rawOpen = pts[0].price;
  const effectiveChange = (s.session_change !== null && s.session_change !== undefined) ? s.session_change : s.change;
  // 昨收须按常规盘涨跌幅反推（盘外涨跌对应的是盘外价，不是常规收盘价）
  const prevRaw = s.change > -100 ? s.price / (1 + s.change / 100) : s.price;
  const high = fmtPrice(rawHigh);
  const low = fmtPrice(rawLow);
  const open = fmtPrice(rawOpen);
  const avgLast = fmtPrice(pts[pts.length - 1].avg);
  const amplitude = prevRaw > 0 ? (rawHigh - rawLow) / prevRaw * 100 : 0;
  state.chartStats = {
    open: rawOpen, high: rawHigh, low: rawLow,
    avg: pts[pts.length - 1].avg, prev: prevRaw, amplitude,
  };
  const chgColor = pnlClass(effChange);
  $('#chartStats').innerHTML = `
    <div class="chart-stat"><span class="cs-label">今开</span><span class="cs-value">${open}</span></div>
    <div class="chart-stat"><span class="cs-label">最高</span><span class="cs-value ${chgColor}">${high}</span></div>
    <div class="chart-stat"><span class="cs-label">最低</span><span class="cs-value ${pnlClass(-1)}">${low}</span></div>
    <div class="chart-stat"><span class="cs-label">均价</span><span class="cs-value">${avgLast}</span></div>`;
  const demoTip = $('#chartDemoTip');
  if (demoTip) demoTip.toggleAttribute('hidden', !isDemo);
  applyPrivacy();
}

function drawChart(pts, up, market) {
  const canvas = $('#chartCanvas');
  const wrap = canvas.parentElement;
  const dpr = window.devicePixelRatio || 1;
  const w = wrap.clientWidth, h = wrap.clientHeight;
  canvas.width = w * dpr; canvas.height = h * dpr;
  const ctx = canvas.getContext('2d');
  ctx.scale(dpr, dpr);
  ctx.clearRect(0, 0, w, h);

  const prices = pts.map(p => p.price);
  const rawMin = Math.min(...prices), rawMax = Math.max(...prices);
  const span = Math.max(rawMax - rawMin, rawMax * 0.004, 0.002);
  const pad = span * 0.14;
  const min = rawMin - pad, max = rawMax + pad;
  const x = i => i / (pts.length - 1) * w;
  const y = v => h - (v - min) / (max - min) * h;
  const color = up ? getComputedStyle(document.documentElement).getPropertyValue('--up').trim()
                   : getComputedStyle(document.documentElement).getPropertyValue('--down').trim();

  // 美股：按真实时间定位盘前/盘中/盘后分区（Yahoo 返回美东 HH:mm，含 23/5 夜盘）
  if (market === 'us') {
    const toMin = t => {
      if (!t) return null;
      const [hh, mm] = String(t).split(':').map(Number);
      return Number.isFinite(hh) && Number.isFinite(mm) ? hh * 60 + mm : null;
    };
    const minutes = pts.map(p => toMin(p.time));
    const first = minutes.find(m => m !== null);
    const last = [...minutes].reverse().find(m => m !== null);
    const posOf = target => {
      if (first === null || last === null || last <= first) return null;
      // 时间轴跨午夜时按 24h 回绕折算
      let span = last - first;
      if (span <= 0) span += 24 * 60;
      let delta = target - first;
      if (delta < 0) delta += 24 * 60;
      if (delta > span) return null;
      return delta / span;
    };
    const openPos = posOf(9 * 60 + 30);   // 09:30 ET
    const closePos = posOf(16 * 60);      // 16:00 ET
    if (openPos !== null && closePos !== null && closePos > openPos) {
      ctx.fillStyle = 'rgba(52,211,153,.06)';
      ctx.fillRect(openPos * w, 0, (closePos - openPos) * w, h);
      ctx.fillStyle = 'rgba(154,163,178,.55)';
      ctx.font = '10px -apple-system, sans-serif';
      ctx.fillText('盘中', openPos * w + 6, 13);
      ctx.fillStyle = 'rgba(157,108,240,.06)';
      ctx.fillRect(closePos * w, 0, w - closePos * w, h);
      ctx.fillStyle = 'rgba(154,163,178,.55)';
      ctx.fillText('盘后/夜盘', closePos * w + 6, 13);
      ctx.strokeStyle = 'rgba(154,163,178,.25)';
      ctx.setLineDash([3, 3]);
      [openPos, closePos].forEach(pos => {
        ctx.beginPath(); ctx.moveTo(pos * w, 0); ctx.lineTo(pos * w, h); ctx.stroke();
      });
      ctx.setLineDash([]);
    }
  }

  // 网格
  ctx.strokeStyle = getComputedStyle(document.documentElement).getPropertyValue('--divider').trim();
  ctx.lineWidth = 1;
  for (let i = 1; i < 4; i++) {
    const gy = h / 4 * i;
    ctx.beginPath(); ctx.moveTo(0, gy); ctx.lineTo(w, gy); ctx.stroke();
  }
  // 面积渐变
  const grad = ctx.createLinearGradient(0, 0, 0, h);
  grad.addColorStop(0, color + '44'); grad.addColorStop(1, color + '00');
  ctx.beginPath();
  ctx.moveTo(0, y(pts[0].price));
  pts.forEach((p, i) => ctx.lineTo(x(i), y(p.price)));
  ctx.lineTo(w, h); ctx.lineTo(0, h); ctx.closePath();
  ctx.fillStyle = grad; ctx.fill();
  // 主线
  ctx.beginPath();
  pts.forEach((p, i) => i === 0 ? ctx.moveTo(x(i), y(p.price)) : ctx.lineTo(x(i), y(p.price)));
  ctx.strokeStyle = color; ctx.lineWidth = 1.8; ctx.lineJoin = 'round'; ctx.stroke();
  // 均价线
  ctx.beginPath();
  pts.forEach((p, i) => i === 0 ? ctx.moveTo(x(i), y(p.avg)) : ctx.lineTo(x(i), y(p.avg)));
  ctx.strokeStyle = '#f0a742'; ctx.lineWidth = 1; ctx.globalAlpha = .7; ctx.stroke();
  ctx.globalAlpha = 1;

  canvas._pts = pts; canvas._x = x; canvas._y = y;
}

// 图表 tooltip
$('#chartCanvas')?.addEventListener('mousemove', (e) => {
  const canvas = $('#chartCanvas');
  if (!canvas._pts) return;
  const rect = canvas.getBoundingClientRect();
  const mx = e.clientX - rect.left;
  const i = Math.max(0, Math.min(canvas._pts.length - 1, Math.round(mx / rect.width * (canvas._pts.length - 1))));
  const p = canvas._pts[i];
  const tip = $('#chartTooltip');
  const timeLabel = p.time || '--:--';
  tip.textContent = privacyHidden
    ? `${timeLabel}  价 ••••  均 ••••`
    : `${timeLabel}  价 ${fmtPrice(p.price)}  均 ${fmtPrice(p.avg)}`;
  tip.style.left = Math.min(rect.width - 160, Math.max(0, mx + 10)) + 'px';
  tip.style.top = '8px';
  tip.style.opacity = '1';
  // 十字准星：竖线跟随鼠标 X，横线跟随价格 Y
  const crossV = $('#crossV'), crossH = $('#crossH');
  if (crossV) { crossV.style.left = mx + 'px'; crossV.style.opacity = '1'; }
  if (crossH) { crossH.style.top = canvas._y(p.price) + 'px'; crossH.style.opacity = '1'; }
});
$('#chartCanvas')?.addEventListener('mouseleave', () => {
  $('#chartTooltip').style.opacity = '0';
  const crossV = $('#crossV'), crossH = $('#crossH');
  if (crossV) crossV.style.opacity = '0';
  if (crossH) crossH.style.opacity = '0';
});

// ---------- 弹层 ----------
function openModal(id) { $('#' + id).classList.add('open'); }
function closeModal(id) { $('#' + id).classList.remove('open'); }
$$('[data-close]').forEach(btn => btn.addEventListener('click', () => closeModal(btn.dataset.close)));
$$('.modal-backdrop').forEach(bg => bg.addEventListener('click', (e) => { if (e.target === bg) closeModal(bg.id); }));
document.addEventListener('keydown', e => { if (e.key === 'Escape') $$('.modal-backdrop.open').forEach(m => closeModal(m.id)); });

// 设置按钮
function openSettingsModal() {
  fillFixedSymbolSelect(state.menuSymbol);
  applyMenuPrivacyUI(state.menuPrivacy);
  if ($('#refreshSelect')) $('#refreshSelect').value = String(autoRefreshSec);
  openModal('settingsModal');
}
$('#settingsBtn')?.addEventListener('click', openSettingsModal);
$('#settingsBtn2')?.addEventListener('click', openSettingsModal);

// 主题切换
function applyTheme(t) {
  document.documentElement.dataset.theme = t;
  localStorage.setItem('sb-theme', t);
}
$('#themeToggle')?.addEventListener('click', () => {
  applyTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark');
  // 重绘当前图表（如果有）：重新拉取真实分时，避免主题切换时退回假数据
  const modal = $('#chartModal');
  if (modal.classList.contains('open') && state.chartStock) {
    const current = state.chartStock;
    api.fetchChart(current.symbol, current.market).then(real => {
      if (!real || !real.length || !modal.classList.contains('open')) return;
      const pts = real.map(p => ({ price: p.price, avg: p.avg_price, time: p.time }));
      drawChart(pts, current.change >= 0, current.market);
    }).catch(() => {});
  }
});

// 市场筛选
$$('.tab').forEach(tab => tab.addEventListener('click', () => {
  $$('.tab').forEach(t => t.classList.remove('active'));
  tab.classList.add('active');
  state.filter = tab.dataset.market;
  renderList();
  syncEtfView();
}));

// 排序
$('#sortBtn')?.addEventListener('click', () => {
  state.sortByChange = !state.sortByChange;
  $('#sortLabel').textContent = state.sortByChange ? '还原' : '排序';
  $('#sortBtn').classList.add('spin');
  setTimeout(() => $('#sortBtn').classList.remove('spin'), 800);
  renderList();
  toast(state.sortByChange ? '已按涨跌幅排序' : '已恢复默认排序');
});

// 简洁 / 详细 模式切换（同时切换窗口尺寸）
function applyViewMode(mode, { resize = true } = {}) {
  state.viewMode = mode === 'compact' ? 'compact' : 'detail';
  document.body.dataset.view = state.viewMode;
  localStorage.setItem('sb-view', state.viewMode);
  const label = $('#viewModeLabel');
  if (label) label.textContent = state.viewMode === 'compact' ? '详细 ▸' : '简洁 ◂';
  const btn = $('#viewModeBtn');
  if (btn) btn.title = state.viewMode === 'compact' ? '切换到详细工作台' : '切换到简洁浮窗';
  // 同步窗口尺寸（Tauri 环境）
  if (resize && isTauri) api.setWindowMode(state.viewMode).catch(() => {});
}
$('#viewModeBtn')?.addEventListener('click', () => {
  applyViewMode(state.viewMode === 'compact' ? 'detail' : 'compact');
  toast(state.viewMode === 'compact' ? '已展开详细工作台' : '已切回简洁浮窗');
});

// ---------- 行情刷新（Tauri 走真实数据源，Web 预览走 mock） ----------
let lastRefreshSuccess = false;

async function refreshQuotes({ silent = false, spinBtn = false } = {}) {
  if (spinBtn) $('#refreshBtn')?.classList.add('spin');
  refreshTime();
  try {
    const quotes = await api.fetchQuotes(state.stocks);
    if (quotes && quotes.length) {
      lastRefreshSuccess = mergeQuotes(quotes) || lastRefreshSuccess;
      if (!silent) toast('行情已从数据源刷新');
    } else {
      // Web 预览：模拟轻微波动，制造"实时跳动"效果
      state.stocks.forEach(s => {
        s.price = Math.max(0.01, s.price * (1 + (Math.random() - .5) * 0.004));
        s.change += (Math.random() - .5) * .2;
      });
      if (!silent) toast('行情已刷新（演示数据）');
    }
  } catch (e) {
    if (!silent) toast('刷新失败：' + (e?.message || e));
  }
  renderList(); renderSummary();
  // K 线弹层打开时同步头部盘外价/涨跌/更新时间，保证盘前盘后夜盘实时可见
  if ($('#chartModal')?.classList.contains('open') && state.chartStock) {
    updateChartHeader(state.chartStock);
  }
  // ETF 页签打开时跟着刷新看板（节流，避免高频轮询）。
  if (state.filter === 'etf') refreshEtf({ silent: true });
  if (spinBtn) setTimeout(() => $('#refreshBtn')?.classList.remove('spin'), 800);
}

$('#refreshBtn')?.addEventListener('click', () => refreshQuotes({ spinBtn: true }));

// ---------- 宽基 ETF 看板（国家队动向） ----------
// 数据来自后端 get_etf_board；Web 预览下用演示数据。金额单位均为「元」。
let etfBoard = null;
let lastEtfFetch = 0;
const ETF_FETCH_INTERVAL = 15 * 1000;

function syncEtfView() {
  const show = state.filter === 'etf';
  $('#etfView')?.toggleAttribute('hidden', !show);
  $('#stockList')?.toggleAttribute('hidden', show);
  if (show) refreshEtf({ silent: true });
}

function fmtYi(v, dp = 1) {
  return v === null || v === undefined || !isFinite(v) ? '—' : (v / 1e8).toFixed(dp);
}
function fmtSgnYi(v, dp = 2) {
  if (v === null || v === undefined || !isFinite(v)) return '—';
  return (v >= 0 ? '+' : '') + (v / 1e8).toFixed(dp);
}
function fmtSgnPct(v, dp = 2) {
  if (v === null || v === undefined || !isFinite(v)) return '—';
  return (v >= 0 ? '+' : '') + v.toFixed(dp) + '%';
}

// 结论规则（与原「汪汪队ETF跟踪器」一致）：放量倍数 + 主动净买入双条件。
function buildEtfVerdict(b) {
  const r = b.ratio;
  const net = b.net === null || b.net === undefined ? null : b.net / 1e8;
  const amt = b.amount / 1e8;
  if (b.state === 'pre') {
    return { title: '还没开盘呢', klass: 'cool', reason: '集合竞价阶段，成交额还没有可比性，等 09:30 之后再看。' };
  }
  if (r === null || r === undefined) {
    return { title: '数据缺失', klass: 'cool', reason: '基准未就绪，请稍后刷新。' };
  }
  let title, klass;
  if (r >= 1.25 && net !== null && net <= -25) { title = '放量出货 · 这不是上班'; klass = 'hot'; }
  else if (r >= 1.35 && net > 0) { title = '国家队上班了'; klass = 'hot'; }
  else if (r >= 1.12 || net >= 10) { title = '有点动静，还看不清'; klass = 'mid'; }
  else { title = '没看出上班迹象'; klass = 'cool'; }
  const netTxt = fmtSgnYi(b.net, 1);
  let reason;
  if (b.state !== 'trading') {
    reason = `收盘口径：全天成交额 ${amt.toFixed(1)} 亿元，为 20 日均额的 ${r.toFixed(2)} 倍；主动净买入 ${netTxt} 亿元。`
      + (r <= 0.85 ? '量能偏冷。' : '');
  } else {
    const calm = r < 1.12 && net !== null && Math.abs(net) < 15;
    reason = `成交额是历史同时点均值的 ${r.toFixed(2)} 倍，主动净买入 ${netTxt} 亿元`
      + (calm ? '，量价都平静。' : '。')
      + `（${b.time} 历史平均已走完全天 ${(b.progress * 100).toFixed(1)}%，分母已同比例缩小，与历史同时刻对比）`;
  }
  return { title, klass, reason };
}

// 近 30 日成交额迷你柱状图；最后一根（空心）为今日。
function etfSparkSvg(spark, today) {
  const values = [...(spark || []), today].filter(v => v > 0);
  if (values.length < 2) return '';
  const W = 76, H = 20, max = Math.max(...values);
  const bw = W / values.length;
  const bars = values.map((v, i) => {
    const h = Math.max(1.5, v / max * (H - 2));
    const last = i === values.length - 1;
    return `<rect x="${(i * bw).toFixed(1)}" y="${(H - h).toFixed(1)}" width="${Math.max(1.5, bw - 1.2).toFixed(1)}" height="${h.toFixed(1)}" rx="0.8" fill="${last ? 'var(--accent)' : 'var(--text-3)'}" opacity="${last ? 1 : 0.55}"/>`;
  }).join('');
  return `<svg class="etf-spark" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" aria-hidden="true">${bars}</svg>`;
}

function renderEtf(b) {
  const v = buildEtfVerdict(b);
  const card = $('#etfVerdict');
  if (card) card.className = 'etf-verdict ' + v.klass;
  const title = $('#etfTitle');
  if (title) { title.textContent = v.title; title.className = 'ev-title' + (v.klass === 'cool' ? ' cool' : ''); }
  const label = $('#etfLabel');
  if (label) label.textContent = '国家队动向 · ' + (b.state === 'trading' ? '实时跟踪' : b.state === 'pre' ? '盘前' : '收盘');
  const reason = $('#etfReason');
  if (reason) reason.textContent = v.reason;
  const ratio = $('#etfRatio');
  if (ratio) ratio.textContent = b.ratio === null || b.ratio === undefined ? '—' : b.ratio.toFixed(2) + '×';
  const ratioLabel = $('#etfRatioLabel');
  if (ratioLabel) ratioLabel.textContent = b.state === 'trading' ? '较同时点历史均值' : '较20日均额';

  const set = (id, text, cls) => {
    const el = $(id);
    if (!el) return;
    el.textContent = text;
    el.className = cls || '';
  };
  set('#etfAmount', fmtYi(b.amount) + ' 亿');
  set('#etfAmountNote', `截至 ${b.time} · 已达成全天日均 ${Math.round(b.progress * 100)}%`);
  const bar = $('#etfProgressBar');
  if (bar) bar.style.width = Math.min(100, b.progress * 100).toFixed(1) + '%';
  set('#etfBaseline', b.baseline === null ? '—' : fmtYi(b.baseline) + ' 亿');
  set('#etfBaselineNote', `同时点进度 ${(b.progress * 100).toFixed(1)}%`);
  set('#etfNet', fmtSgnYi(b.net) + ' 亿', b.net > 0 ? 'up' : b.net < 0 ? 'down' : '');
  set('#etfWchg', fmtSgnPct(b.weighted_change), b.weighted_change > 0 ? 'up' : b.weighted_change < 0 ? 'down' : '');
  set('#etfDate', '规模加权 · ' + b.date);

  const box = $('#etfList');
  if (!box) return;
  const byAmount = (x, y) => y.amount - x.amount;
  const core = b.rows.filter(r => r.core).sort(byAmount);
  const ext = b.rows.filter(r => !r.core).sort(byAmount);
  const row = r => {
    const netCls = r.active_net > 0 ? 'up' : r.active_net < 0 ? 'down' : '';
    const hot = r.ratio !== null && r.ratio !== undefined && r.ratio >= 1.35;
    const scale = r.scale === null || r.scale === undefined ? '' : ` · 规模 ${Math.round(r.scale)}亿`;
    return `<div class="etf-row" data-symbol="${r.symbol}">
      <div class="er-name"><b>${r.name}</b><span>${r.index_name} · ${r.symbol.slice(2)}${scale}</span></div>
      <div class="er-cell"><b data-amount>${fmtYi(r.amount)}</b><span>成交额</span></div>
      <div class="er-cell"><b class="${hot ? 'up' : ''}">${r.ratio === null || r.ratio === undefined ? '—' : r.ratio.toFixed(2) + '×'}</b><span>较20日均</span></div>
      <div class="er-cell"><b class="${netCls}" data-amount>${fmtSgnYi(r.active_net)}</b><span>主动净买入</span></div>
      <div class="er-cell"><b class="${pnlClass(r.change_percent)}">${fmtSgnPct(r.change_percent)}</b><span>涨跌</span></div>
      ${etfSparkSvg(r.sparkline, r.amount)}
    </div>`;
  };
  const head = (text, note) => `<div class="etf-group">${text}<span>${note}</span></div>`;
  box.innerHTML = head('宽基核心池', '计入合计口径') + (core.map(row).join('') || '<div class="etf-empty">暂无数据</div>')
    + head('扩展观察', '仅作对照') + (ext.map(row).join('') || '<div class="etf-empty">暂无数据</div>');
  applyPrivacy();
}

// Web 预览用的演示数据，结构与后端 EtfBoard 一致。
function mockEtfBoard() {
  const now = new Date();
  const pad = n => String(n).padStart(2, '0');
  const mk = (symbol, name, index_name, core, amount, net, chg) => ({
    symbol, name, index_name, core, price: 1, change_percent: chg, amount,
    scale: amount / 2e7, avg20_amount: amount / 1.1, ratio: 1.1, active_net: net,
    sparkline: Array.from({ length: 30 }, (_, i) => amount * (0.6 + 0.5 * Math.abs(Math.sin(i * 1.7 + amount % 5)))),
  });
  const rows = [
    mk('sh510300', '沪深300ETF华泰柏瑞', '沪深300', true, 44.4e8, 3.2e8, -0.64),
    mk('sh510050', '上证50ETF华夏', '上证50', true, 21.4e8, 1.1e8, -0.76),
    mk('sh588000', '科创50ETF华夏', '科创50', true, 102.6e8, -6.4e8, -2.93),
    mk('sz159915', '创业板ETF易方达', '创业板指', true, 144.5e8, 9.8e8, -0.72),
    mk('sh510500', '中证500ETF南方', '中证500', true, 18.9e8, 0.6e8, -0.81),
    mk('sh512100', '中证1000ETF南方', '中证1000', true, 15.2e8, -0.9e8, -1.02),
    mk('sh512480', '半导体ETF', '中证半导', false, 22.7e8, 2.4e8, 1.35),
    mk('sh512880', '证券ETF', '中证全指证券', false, 12.1e8, -0.7e8, -1.1),
    mk('sh513100', '纳指ETF', '纳斯达克100', false, 9.8e8, 0.3e8, 0.42),
  ];
  const coreRows = rows.filter(r => r.core);
  const amount = coreRows.reduce((s, r) => s + r.amount, 0);
  return {
    date: `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`,
    time: `${pad(now.getHours())}:${pad(now.getMinutes())}`,
    state: 'closed', progress: 1, amount,
    baseline: amount / 1.12, ratio: 1.12, net: 7.4e8,
    weighted_change: coreRows.reduce((s, r) => s + r.amount * r.change_percent, 0) / amount,
    rows,
  };
}

async function refreshEtf({ silent = false } = {}) {
  // 节流：自动刷新定时器可能比看板自身的间隔更密。
  if (silent && Date.now() - lastEtfFetch < ETF_FETCH_INTERVAL) return;
  lastEtfFetch = Date.now();
  try {
    const board = await api.getEtfBoard();
    etfBoard = board || mockEtfBoard();
    renderEtf(etfBoard);
    if (!silent) toast('ETF 看板已刷新');
  } catch (e) {
    const reason = $('#etfReason');
    if (!etfBoard && reason) reason.textContent = '看板加载失败：' + (e?.message || e);
    if (!silent) toast('ETF 看板刷新失败：' + (e?.message || e));
  }
}

// ---------- 隐私：隐藏金额（分享文本同步打码） ----------
let privacyHidden = localStorage.getItem('sb-privacy') === 'hidden';

function applyPrivacy() {
  document.documentElement.setAttribute('data-privacy', privacyHidden ? 'hidden' : 'show');
  $$('[data-amount]').forEach(el => {
    if (privacyHidden) {
      // 渲染函数会重写 textContent：只要当前不是遮罩值，就记录新的原始值
      if (el.textContent !== '•••••') el.dataset.orig = el.textContent;
      el.textContent = '•••••';
      el.classList.add('masked');
    } else if (el.dataset.orig !== undefined) {
      el.textContent = el.dataset.orig;
      delete el.dataset.orig;
      el.classList.remove('masked');
    }
  });
}
function setPrivacy(hidden) {
  privacyHidden = hidden;
  localStorage.setItem('sb-privacy', hidden ? 'hidden' : 'show');
  applyPrivacy();
  // 同步到后端：菜单栏托盘汇总行同步打码
  api.setHideAmount(hidden).catch(() => {});
  toast(hidden ? '金额已隐藏' : '金额已显示');
}
$('#privacyToggle')?.addEventListener('click', () => setPrivacy(!privacyHidden));

// ---------- 桌面版窗口拖拽（隐形原生体验） ----------
// 顶部原生标题栏带（0–38px）以及品牌栏空白区域直接支持按住拖动窗口，无需丑陋的显式抓手条；
// 交互按钮/输入控件全部排除，避免误触。
(function setupWindowDrag() {
  if (!isTauri) return;
  const startDrag = () => {
    try { window.__TAURI_INTERNALS__.invoke('plugin:window|start_dragging', {}); } catch (e) { /* 忽略 */ }
  };
  const NO_DRAG_SEL = 'button, a, input, select, textarea, label, [role="button"], .icon-btn, .close-btn';
  document.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return;
    if (e.target.closest(NO_DRAG_SEL)) return;
    const inTopZone = e.clientY <= 38;
    const modalOpen = !!document.querySelector('.modal-backdrop.open');
    const inHeader = !modalOpen && !!e.target.closest('.panel-header');
    if (!inTopZone && !inHeader) return;
    e.preventDefault();
    startDrag();
  });
})();
// 遮罩状态下也从缓存的原始值生成分享文本
function rawText(sel) {
  const el = $(sel);
  if (!el) return '—';
  return el.dataset.orig !== undefined ? el.dataset.orig : el.textContent;
}
// 分享弹层打开时以「分享隐私」开关为准；否则跟随全局眼睛开关
let sharePrivate = false;
function hideAmount(v) {
  const modal = $('#shareModal');
  const masked = modal && modal.classList.contains('open') ? sharePrivate : privacyHidden;
  return masked ? '••••' : v;
}
function shareStamp() {
  const d = new Date(), pad = n => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

// ---------- 一键分享：复制排版好的文本到剪贴板 ----------
async function copyText(text) {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch (e) { /* 回退到 execCommand */ }
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.style.cssText = 'position:fixed;top:0;left:0;opacity:0';
  document.body.appendChild(ta);
  ta.select();
  let ok = false;
  try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
  ta.remove();
  return ok;
}
async function finishShare(text) {
  const ok = await copyText(text);
  toast(ok ? '已复制到剪贴板，去粘贴分享吧～' : '复制失败，请检查浏览器剪贴板权限');
}

async function sharePortfolio() {
  const mv = rawText('#summaryTotal'), day = rawText('#dayPnl'), flt = rawText('#floatPnl');
  const held = state.stocks
    .filter(x => x.cost && x.shares)
    .sort((a, b) => toCNY(b.price * b.shares, b.market) - toCNY(a.price * a.shares, a.market))
    .slice(0, 3)
    .map(x => `· ${x.name} ${fmtChange(x.change)}${privacyHidden ? '' : '  ' + fmtStockMoney((x.price - x.cost) * x.shares, x.market, true)}`);
  const lines = [
    `【Stockbar Studio · 持仓快照 ${shareStamp()}】`,
    `总市值 ${hideAmount(mv)} ｜ 今日 ${hideAmount(day)} ｜ 浮盈 ${hideAmount(flt)}`,
    ...(held.length ? ['主要持仓：', ...held] : []),
    '— 数据来自 Stockbar Studio，仅供参考，不构成投资建议',
  ];
  await finishShare(lines.join('\n'));
}

async function shareStock(s) {
  if (!s) return;
  const lines = [
    `【Stockbar Studio · 个股 ${shareStamp()}】`,
    `${s.name}（${s.symbol}）  ${hideAmount(fmtPrice(s.price))}  ${fmtChange(s.change)}`,
    s.cost && s.shares
      ? `持仓 ${hideAmount(s.shares + ' 股')} · 成本 ${hideAmount(fmtPrice(s.cost))} · 浮盈 ${hideAmount(fmtStockMoney((s.price - s.cost) * s.shares, s.market, true))}`
      : '未持仓',
    '— 行情仅供参考，不构成投资建议',
  ];
  await finishShare(lines.join('\n'));
}

// 个股纯行情：只有代码、现价、涨跌幅与时间，不含持仓/成本/盈亏，更不打码
async function shareStockQuote(s) {
  if (!s) return;
  const lines = [
    `【Stockbar Studio · 个股行情 ${shareStamp()}】`,
    `${s.name}（${s.symbol}）  ${MARKET_LABEL[s.market] || s.market}`,
    `现价 ${fmtPrice(s.price)}  涨跌幅 ${fmtChange(s.change)}`,
    '— 行情仅供参考，不构成投资建议',
  ];
  await finishShare(lines.join('\n'));
}

// 仅分享行情：只列自选股名称、现价与涨跌幅，不包含任何持仓、成本与盈亏信息
async function shareQuotes() {
  const list = state.stocks.slice().sort((a, b) => b.change - a.change);
  if (!list.length) { toast('还没有可分享的自选股'); return; }
  const byMarket = { cn: 'A股', hk: '港股', us: '美股' };
  const lines = [`【Stockbar Studio · 自选行情 ${shareStamp()}】`];
  for (const m of ['cn', 'hk', 'us']) {
    const group = list.filter(x => x.market === m);
    if (!group.length) continue;
    lines.push(`${byMarket[m]}：`);
    for (const x of group) {
      lines.push(`· ${x.name}  ${fmtPrice(x.price)}  ${fmtChange(x.change)}`);
    }
  }
  lines.push('— 行情仅供参考，不构成投资建议');
  await finishShare(lines.join('\n'));
}

async function shareEtf() {
  if (!etfBoard) {
    toast('ETF 看板还没加载好，稍等一下喵');
    return;
  }
  const b = etfBoard;
  const verdict = buildEtfVerdict(b);
  const top = b.rows.filter(r => r.core).sort((x, y) => y.amount - x.amount).slice(0, 3)
    .map(r => `${r.name} ${r.ratio === null || r.ratio === undefined ? '—' : r.ratio.toFixed(2) + '×'}`);
  const lines = [
    `【Stockbar Studio · 国家队动向 ${b.date} ${b.state === 'trading' ? '盘中' : '收盘'}】`,
    verdict.title,
    `核心池成交额 ${hideAmount(fmtYi(b.amount) + ' 亿')} · 为 20 日均额的 ${b.ratio === null || b.ratio === undefined ? '—' : b.ratio.toFixed(2) + ' 倍'} · 主动净买入 ${hideAmount(fmtSgnYi(b.net) + ' 亿')}`,
    ...(top.length ? ['放量前列：' + top.join('、')] : []),
    '※ 量价推测，不构成对任何机构当日交易的确认',
  ];
  await finishShare(lines.join('\n'));
}

// ---------- 分享卡片：Canvas 绘制成 PNG（参考开源 share-card 的排版思路：
// 品牌头 → 主视觉数字 → 指标格 → 明细行 → 免责声明），一键复制图片或保存 ----------
let shareKind = 'quotes'; // 默认分享仅行情：不含任何持仓与金额，也不需要打码

// 分享卡片猫咪贴纸：涨用狂喜猫、跌用崩溃猫（用户提供的贴纸，单帧 GIF 保留透明背景）
const shareCats = {};
function shareCatImage(up) {
  const key = up ? 'bull' : 'bear';
  if (!shareCats[key]) {
    const img = new Image();
    img.onload = () => {
      if ($('#shareModal')?.classList.contains('open') && shareKind) drawShareCard(shareKind);
    };
    img.src = `assets/cat-${key}.gif`;
    shareCats[key] = img;
  }
  return shareCats[key];
}

function scRound(ctx, x, y, w, h, r) {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
}
function scText(ctx, text, x, y, size, color, weight = '400', align = 'left') {
  ctx.font = `${weight} ${size}px -apple-system, "PingFang SC", "Microsoft YaHei", sans-serif`;
  ctx.fillStyle = color;
  ctx.textAlign = align;
  ctx.textBaseline = 'alphabetic';
  ctx.fillText(String(text), x, y);
}
function scBox(ctx, x, y, w, h, label, value, color = '#f2f4f8') {
  ctx.fillStyle = 'rgba(255,255,255,.045)';
  scRound(ctx, x, y, w, h, 14); ctx.fill();
  ctx.strokeStyle = 'rgba(255,255,255,.07)'; ctx.lineWidth = 1; ctx.stroke();
  scText(ctx, label, x + 18, y + 30, 15, '#8b94a8', '500');
  scText(ctx, value, x + 18, y + 68, 25, color, '700');
}

// 卡片内嵌分时走势（只画真实分时点；点数不足时留白说明）
function drawMiniTrend(ctx, pts, x, y, w, h, color) {
  ctx.fillStyle = 'rgba(255,255,255,.035)';
  scRound(ctx, x, y, w, h, 16); ctx.fill();
  ctx.strokeStyle = 'rgba(255,255,255,.07)'; ctx.lineWidth = 1; ctx.stroke();
  scText(ctx, '分时走势', x + 18, y + 26, 14, '#8b94a8', '600');
  if (!pts || pts.length < 2) {
    scText(ctx, '暂无分时数据', x + w / 2, y + h / 2 + 8, 18, '#8b94a8', '500', 'center');
    return;
  }
  const prices = pts.map(p => p.price);
  let rawMin = Math.min(...prices), rawMax = Math.max(...prices);
  const span = Math.max(rawMax - rawMin, rawMax * 0.006, 0.001);
  const pad = span * 0.16;
  const min = rawMin - pad, max = rawMax + pad;
  const left = x + 18, right = x + w - 18, top = y + 42, bottom = y + h - 30;
  const px = i => left + (right - left) * i / (pts.length - 1);
  const py = v => bottom - (v - min) / (max - min) * (bottom - top);

  ctx.strokeStyle = 'rgba(255,255,255,.045)';
  ctx.lineWidth = 1;
  for (let i = 1; i < 4; i++) {
    const gy = top + (bottom - top) * i / 4;
    ctx.beginPath(); ctx.moveTo(left, gy); ctx.lineTo(right, gy); ctx.stroke();
  }
  const grad = ctx.createLinearGradient(0, top, 0, bottom);
  grad.addColorStop(0, color + '3d'); grad.addColorStop(1, color + '00');
  ctx.beginPath();
  ctx.moveTo(left, py(pts[0].price));
  pts.forEach((p, i) => ctx.lineTo(px(i), py(p.price)));
  ctx.lineTo(right, bottom); ctx.lineTo(left, bottom); ctx.closePath();
  ctx.fillStyle = grad; ctx.fill();
  ctx.beginPath();
  pts.forEach((p, i) => i === 0 ? ctx.moveTo(px(i), py(p.price)) : ctx.lineTo(px(i), py(p.price)));
  ctx.strokeStyle = color; ctx.lineWidth = 2.2; ctx.lineJoin = 'round'; ctx.stroke();
  ctx.beginPath();
  pts.forEach((p, i) => {
    const v = p.avg > 0 ? p.avg : p.price;
    i === 0 ? ctx.moveTo(px(i), py(v)) : ctx.lineTo(px(i), py(v));
  });
  ctx.strokeStyle = 'rgba(138,180,255,.75)'; ctx.lineWidth = 1.2; ctx.stroke();
  scText(ctx, pts[0].time || '--:--', left, y + h - 10, 12, '#8b94a8', '500');
  scText(ctx, pts[pts.length - 1].time || '--:--', right, y + h - 10, 12, '#8b94a8', '500', 'right');
}

function drawShareCard(kind) {
  const canvas = $('#shareCanvas');
  const ctx = canvas.getContext('2d');
  const W = canvas.width, H = canvas.height;
  const INK = '#f2f4f8', MUTED = '#8b94a8', UP = '#ff5b5b', DOWN = '#16a34a', ACCENT = '#8ab4ff';
  const isStock = kind === 'stock' || kind === 'stock_quotes';

  const bg = ctx.createLinearGradient(0, 0, W, H);
  bg.addColorStop(0, '#1b2030'); bg.addColorStop(1, '#0e1220');
  ctx.fillStyle = bg; ctx.fillRect(0, 0, W, H);
  const glow = ctx.createRadialGradient(820, 80, 0, 820, 80, 360);
  glow.addColorStop(0, 'rgba(91,141,239,.20)'); glow.addColorStop(1, 'rgba(91,141,239,0)');
  ctx.fillStyle = glow; ctx.fillRect(0, 0, W, 420);

  // 紧凑品牌头
  const mark = ctx.createLinearGradient(56, 40, 94, 78);
  mark.addColorStop(0, '#5b8def'); mark.addColorStop(1, '#7c6cf0');
  ctx.fillStyle = mark; scRound(ctx, 56, 40, 38, 38, 11); ctx.fill();
  scText(ctx, 'S', 75, 67, 21, '#fff', '800', 'center');
  scText(ctx, 'Stockbar Studio', 106, 64, 21, INK, '700');
  scText(ctx, '行情快照', 106, 84, 13, MUTED, '500');
  scText(ctx, shareStamp(), W - 190, 68, 14, MUTED, '500', 'right');
  const line = ctx.createLinearGradient(56, 106, W - 56, 106);
  line.addColorStop(0, '#5b8def'); line.addColorStop(.55, '#7c6cf0'); line.addColorStop(1, 'rgba(124,108,240,0)');
  ctx.strokeStyle = line; ctx.lineWidth = 2;
  ctx.beginPath(); ctx.moveTo(56, 106); ctx.lineTo(W - 56, 106); ctx.stroke();

  let title = '', hero = '', heroColor = INK, heroSize = 48;
  let boxes = [], section = '', rows = [], trend = null;

  if (kind === 'portfolio') {
    title = '持仓总览';
    hero = hideAmount(rawText('#summaryTotal'));
    const day = hideAmount(rawText('#dayPnl')), flt = hideAmount(rawText('#floatPnl'));
    const rateRaw = rawText('#detailRate');
    boxes = [
      ['今日盈亏', day, day.includes('-') ? DOWN : UP],
      ['浮动盈亏', flt, flt.includes('-') ? DOWN : UP],
      ['持仓市值', hideAmount(rawText('#marketValue')), INK],
      ['收益率', rateRaw, rateRaw.includes('-') ? DOWN : UP],
    ];
    section = '主要持仓';
    rows = state.stocks.filter(s => s.cost && s.shares)
      .sort((a, b) => toCNY(b.price * b.shares, b.market) - toCNY(a.price * a.shares, a.market))
      .slice(0, 5).map(s => [s.name, fmtChange(s.change), pnlClass(s.change) === 'up' ? UP : DOWN]);
  } else if (kind === 'quotes') {
    title = '市场一览';
    const list = state.stocks.slice().sort((a, b) => b.change - a.change);
    const upCnt = list.filter(x => x.change >= 0).length;
    hero = `${list.length} 只自选 · ${upCnt} 涨 ${list.length - upCnt} 跌`;
    heroSize = 38;
    boxes = [
      ['A股', `${list.filter(x => x.market === 'cn').length} 只`, INK],
      ['港股', `${list.filter(x => x.market === 'hk').length} 只`, INK],
      ['美股', `${list.filter(x => x.market === 'us').length} 只`, INK],
      ['上涨占比', list.length ? `${Math.round(upCnt / list.length * 100)}%` : '—', upCnt >= list.length / 2 ? UP : DOWN],
    ];
    section = '涨跌一览';
    rows = list.slice(0, 6).map(x => [
      `${x.name}  ${fmtPrice(x.price)}`, fmtChange(x.change),
      pnlClass(x.change) === 'up' ? UP : DOWN,
    ]);
  } else if (kind === 'stock' || kind === 'stock_quotes') {
    const s = state.chartStock;
    if (!s) return;
    const st = state.chartStats;
    const prev = st?.prev || s.price / (1 + s.change / 100);
    const high = st?.high ?? s.price, low = st?.low ?? s.price, avg = st?.avg ?? s.price;
    const amp = st?.amplitude ?? 0;
    title = `${s.name}（${s.symbol}）`;
    hero = `${kind === 'stock' ? hideAmount(fmtPrice(s.price)) : fmtPrice(s.price)}  ${fmtChange(s.change)}`;
    heroColor = pnlClass(s.change) === 'up' ? UP : DOWN;
    trend = state.chartPts;
    boxes = [
      ['今开', fmtPrice(st?.open ?? s.price), INK],
      ['最高', fmtPrice(high), UP],
      ['最低', fmtPrice(low), DOWN],
      ['均价', fmtPrice(avg), ACCENT],
    ];
    if (kind === 'stock') {
      section = '持仓明细';
      rows = [
        ['持仓', s.cost && s.shares ? hideAmount(String(s.shares)) + ' 股' : '未持仓', INK],
        ['成本', s.cost ? hideAmount(fmtPrice(s.cost)) : '—', INK],
        ['浮动盈亏', s.cost && s.shares ? hideAmount(fmtStockMoney((s.price - s.cost) * s.shares, s.market, true)) : '—', INK],
        ['更新于', shareStamp().slice(11, 16), INK],
      ];
    } else {
      section = '关键价位';
      rows = [
        ['昨收', fmtPrice(prev), INK],
        ['振幅', `${amp.toFixed(2)}%`, INK],
        ['相对均价', fmtChange(avg > 0 ? (s.price - avg) / avg * 100 : 0), heroColor],
        ['更新于', shareStamp().slice(11, 16), INK],
      ];
    }
  } else {
    if (!etfBoard) return;
    const b = etfBoard, verdict = buildEtfVerdict(b);
    title = `国家队动向 · ${b.state === 'trading' ? '盘中' : b.state === 'pre' ? '盘前' : '收盘'}`;
    hero = verdict.title;
    heroColor = verdict.klass === 'hot' ? '#ff8a65' : verdict.klass === 'mid' ? '#e8a33c' : INK;
    heroSize = 42;
    const ratioTxt = b.ratio === null || b.ratio === undefined ? '—' : b.ratio.toFixed(2) + '×';
    boxes = [
      ['核心池成交额', hideAmount(fmtYi(b.amount) + ' 亿'), INK],
      ['较20日均额', ratioTxt, ACCENT],
      ['主动净买入', hideAmount(fmtSgnYi(b.net) + ' 亿'), b.net > 0 ? UP : b.net < 0 ? DOWN : INK],
      ['加权涨跌', fmtSgnPct(b.weighted_change), (b.weighted_change || 0) >= 0 ? UP : DOWN],
    ];
    section = '放量前列';
    rows = b.rows.filter(r => r.core).sort((x, y) => y.amount - x.amount).slice(0, 5)
      .map(r => [r.name, r.ratio === null || r.ratio === undefined ? '—' : r.ratio.toFixed(2) + '×', (r.ratio || 0) >= 1.35 ? UP : INK]);
  }

  // 情绪贴纸（小尺寸角标，不抢数据）
  let moodUp = false;
  if (kind === 'quotes') {
    moodUp = state.stocks.filter(x => x.change >= 0).length >= state.stocks.filter(x => x.change < 0).length;
  } else if (isStock) {
    moodUp = (state.chartStock?.change || 0) >= 0;
  } else if (kind === 'portfolio') {
    const dayRaw = rawText('#dayPnl').trim();
    moodUp = !!dayRaw && !dayRaw.startsWith('-');
  } else {
    moodUp = (etfBoard?.weighted_change || 0) >= 0;
  }
  const cat = shareCatImage(moodUp);
  if (cat.complete && cat.naturalWidth) {
    ctx.save();
    const halo = ctx.createRadialGradient(792, 100, 6, 792, 100, 84);
    halo.addColorStop(0, moodUp ? 'rgba(255,71,19,.22)' : 'rgba(22,163,74,.20)');
    halo.addColorStop(1, 'rgba(0,0,0,0)');
    ctx.fillStyle = halo;
    ctx.beginPath(); ctx.arc(792, 100, 84, 0, Math.PI * 2); ctx.fill();
    ctx.drawImage(cat, 734, 44, 118, 118);
    ctx.restore();
  }

  scText(ctx, title, 56, 166, 28, INK, '700');
  scText(ctx, hero, 56, 234, heroSize, heroColor, '800');

  const boxW = 384, boxH = 92, boxGap = 16;
  let y = 268;
  if (isStock) {
    drawMiniTrend(ctx, trend, 56, y, W - 112, 196, heroColor);
    y += 212;
  }
  boxes.forEach((b, i) => {
    const bx = 56 + (i % 2) * (boxW + boxGap);
    const by = y + Math.floor(i / 2) * (boxH + boxGap);
    ctx.fillStyle = 'rgba(255,255,255,.045)';
    scRound(ctx, bx, by, boxW, boxH, 12); ctx.fill();
    ctx.strokeStyle = 'rgba(255,255,255,.07)'; ctx.lineWidth = 1; ctx.stroke();
    scText(ctx, b[0], bx + 16, by + 28, 13, MUTED, '500');
    scText(ctx, b[1], bx + 16, by + 66, 23, b[2], '700');
  });
  y += boxH * 2 + boxGap + 28;

  scText(ctx, section, 56, y, 16, MUTED, '600');
  y += 18;
  ctx.strokeStyle = 'rgba(255,255,255,.08)'; ctx.lineWidth = 1;
  ctx.beginPath(); ctx.moveTo(56, y); ctx.lineTo(W - 56, y); ctx.stroke();
  const rowGap = isStock ? 46 : 58;
  rows.forEach((r, i) => {
    const ry = y + 40 + i * rowGap;
    scText(ctx, r[0], 56, ry, 20, INK, '600');
    scText(ctx, r[1], W - 56, ry, 22, r[2], '700', 'right');
    if (i < rows.length - 1) {
      ctx.strokeStyle = 'rgba(255,255,255,.045)';
      ctx.beginPath(); ctx.moveTo(56, ry + 16); ctx.lineTo(W - 56, ry + 16); ctx.stroke();
    }
  });

  ctx.strokeStyle = 'rgba(255,255,255,.08)';
  ctx.beginPath(); ctx.moveTo(56, H - 58); ctx.lineTo(W - 56, H - 58); ctx.stroke();
  const note = kind === 'etf'
    ? '※ 量价推测，不构成对任何机构当日交易的确认'
    : '数据来自 Stockbar Studio · 仅供参考';
  scText(ctx, note, 56, H - 26, 14, MUTED, '500');
  scText(ctx, 'Stockbar Studio', W - 56, H - 26, 14, ACCENT, '600', 'right');
}

function shareContextOf(kind) {
  if (kind === 'stock_quotes' || kind === 'stock') return 'stock';
  if (kind === 'etf') return 'etf';
  return 'portfolio';
}
function shareTitleOf(kind) {
  if (kind === 'etf') return '分享 · 国家队动向';
  if (kind === 'stock') return '分享 · 个股（含持仓）';
  if (kind === 'stock_quotes') return '分享 · 个股行情';
  if (kind === 'quotes') return '分享 · 仅行情';
  return '分享 · 持仓快照';
}
function applyShareContentUI(kind) {
  const ctx = shareContextOf(kind);
  const contentRow = $('#shareContentRow');
  if (contentRow) contentRow.style.display = ctx === 'etf' ? 'none' : '';
  // 两个选项按上下文切换文案：持仓↔仅行情；个股含持仓↔个股纯行情
  const segs = $$('#shareContentSeg .seg');
  if (segs[0]) {
    segs[0].dataset.value = ctx === 'stock' ? 'stock' : 'portfolio';
    segs[0].textContent = ctx === 'stock' ? '含持仓' : '持仓';
  }
  if (segs[1]) {
    segs[1].dataset.value = ctx === 'stock' ? 'stock_quotes' : 'quotes';
    segs[1].textContent = '仅行情';
  }
  const activeVal = (ctx === 'stock')
    ? (kind === 'stock' ? 'stock' : 'stock_quotes')
    : (kind === 'quotes' ? 'quotes' : 'portfolio');
  segs.forEach(s => s.classList.toggle('active', s.dataset.value === activeVal));
  const privacyRow = $('#sharePrivacyRow');
  // 纯行情卡片不含任何持仓金额，隐私打码开关无意义，自动隐藏
  const pure = kind === 'quotes' || kind === 'stock_quotes';
  if (privacyRow) privacyRow.style.display = pure || ctx === 'etf' ? 'none' : '';
  const modalTitle = $('#shareModalTitle');
  if (modalTitle) modalTitle.textContent = shareTitleOf(kind);
}

function openShareCard(kind) {
  if (kind === 'etf' && !etfBoard) { toast('ETF 看板还没加载好，稍等一下喵'); return; }
  if ((kind === 'stock' || kind === 'stock_quotes') && !state.chartStock) { return; }
  if (kind === 'stock' || kind === 'stock_quotes') closeModal('chartModal');
  // 个股入口默认走纯行情（不含持仓金额、无需打码）
  shareKind = kind === 'stock' ? 'stock_quotes' : kind;
  sharePrivate = privacyHidden;
  $$('#sharePrivacySeg .seg').forEach(s => s.classList.toggle('active', s.dataset.value === (sharePrivate ? 'hide' : 'show')));
  applyShareContentUI(shareKind);
  drawShareCard(shareKind);
  openModal('shareModal');
}

$('#shareBtn')?.addEventListener('click', () => openShareCard(state.filter === 'etf' ? 'etf' : 'quotes'));
$('#sharePortfolioBtn')?.addEventListener('click', () => openShareCard('portfolio'));
$('#shareEtfBtn')?.addEventListener('click', () => openShareCard('etf'));
$('#shareStockBtn')?.addEventListener('click', () => openShareCard('stock'));
$('#shareCopyTextBtn')?.addEventListener('click', () => {
  if (shareKind === 'etf') shareEtf();
  else if (shareKind === 'stock') shareStock(state.chartStock);
  else if (shareKind === 'stock_quotes') shareStockQuote(state.chartStock);
  else if (shareKind === 'quotes') shareQuotes();
  else sharePortfolio();
});
// 分享内容切换：持仓 ↔ 仅行情（含纯个股行情），隐私行随类型自动显隐
$$('#shareContentSeg .seg').forEach(seg => seg.addEventListener('click', () => {
  const val = seg.dataset.value;
  if (!['portfolio', 'quotes', 'stock', 'stock_quotes'].includes(val)) return;
  shareKind = val;
  applyShareContentUI(shareKind);
  drawShareCard(shareKind);
}));
$('#shareDownloadBtn')?.addEventListener('click', () => {
  const a = document.createElement('a');
  a.download = `Stockbar-${shareKind}-${new Date().toISOString().slice(0, 10)}.png`;
  a.href = $('#shareCanvas').toDataURL('image/png');
  a.click();
  toast('卡片图片已保存');
});
$$('#sharePrivacySeg .seg').forEach(seg => seg.addEventListener('click', () => {
  $$('#sharePrivacySeg .seg').forEach(s => s.classList.remove('active'));
  seg.classList.add('active');
  sharePrivate = seg.dataset.value === 'hide';
  // 卡片实时重绘；分享文字在点击复制时也会读取同一开关
  drawShareCard(shareKind);
  toast(sharePrivate ? '分享内容已隐藏金额' : '分享内容显示金额');
}));
$('#shareCopyImageBtn')?.addEventListener('click', async () => {
  try {
    const blob = await new Promise(resolve => $('#shareCanvas').toBlob(resolve, 'image/png'));
    if (!blob) throw new Error('生成图片失败');
    if (!navigator.clipboard || !window.ClipboardItem) throw new Error('当前环境不支持复制图片');
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
    toast('卡片图片已复制，去粘贴分享吧～');
  } catch (e) {
    toast('复制图片不可用，请点「保存图片」');
  }
});
applyPrivacy();

// ---------- 自动刷新定时器 ----------
let quoteTimer = null;
let rateTimer = null;
let lastBackendSyncAt = 0;
let autoRefreshSec = parseInt(localStorage.getItem('sb-refresh') || '10', 10);

function setupAutoRefresh(sec) {
  autoRefreshSec = sec > 0 ? sec : 10;
  localStorage.setItem('sb-refresh', String(autoRefreshSec));
  if (quoteTimer) clearInterval(quoteTimer);
  // 桌面版优先接收后端推送的 quotes-updated（窗口隐藏也不受节流、且避免重复请求）；
  // 若超过阈值未收到后端推送，则由前端定时器兜底静默刷新。Web 预览直接走前端定时。
  quoteTimer = setInterval(() => {
    if (isTauri && Date.now() - lastBackendSyncAt < autoRefreshSec * 850) return;
    refreshQuotes({ silent: true });
  }, autoRefreshSec * 1000);
  // 汇率每 5 分钟刷新一次（汇率变化慢，无需高频）
  if (rateTimer) clearInterval(rateTimer);
  rateTimer = setInterval(refreshRates, 5 * 60 * 1000);
}

// 退出
$('#quitBtn')?.addEventListener('click', () => toast('演示模式下不会真正退出哦～'));

// 设置项
$$('#colorThemeSeg .seg').forEach(seg => seg.addEventListener('click', () => {
  $$('#colorThemeSeg .seg').forEach(s => s.classList.remove('active'));
  seg.classList.add('active');
  state.colorTheme = seg.dataset.value;
  document.documentElement.dataset.color = state.colorTheme;
  localStorage.setItem('sb-color', state.colorTheme);
  renderList(); renderSummary();
}));
$$('#appearanceSeg .seg').forEach(seg => seg.addEventListener('click', () => {
  $$('#appearanceSeg .seg').forEach(s => s.classList.remove('active'));
  seg.classList.add('active');
  applyTheme(seg.dataset.value);
}));
$$('#currencySeg .seg').forEach(seg => seg.addEventListener('click', () => {
  $$('#currencySeg .seg').forEach(s => s.classList.remove('active'));
  seg.classList.add('active');
  state.currencyMode = seg.dataset.value;
  localStorage.setItem('sb-currency', state.currencyMode);
  renderList(); renderSummary();
}));

// 菜单栏模式：固定 / 轮转
function applyMenuModeUI(mode) {
  const row = $('#fixedSymbolRow');
  if (row) row.style.display = mode === 'fixed' ? '' : 'none';
}
$$('#menuModeSeg .seg').forEach(seg => seg.addEventListener('click', () => {
  $$('#menuModeSeg .seg').forEach(s => s.classList.remove('active'));
  seg.classList.add('active');
  state.menuMode = seg.dataset.value;
  localStorage.setItem('sb-menu-mode', state.menuMode);
  applyMenuModeUI(state.menuMode);
}));
// 菜单栏隐私：标准 / 隐蔽（短码+涨跌、托盘打码）/ 纯图标
function stealthShortCode(symbol) {
  const clean = String(symbol || '').toLowerCase()
    .replace(/^(sh|sz|bj|hk|us_|gb_)/, '')
    .split('.')[0].toUpperCase();
  return /^\d+$/.test(clean) && clean.length > 4 ? clean.slice(-4) : clean.slice(0, 4);
}
function applyMenuPrivacyUI(mode) {
  const normalized = mode === 'stealth' || mode === 'icon' ? mode : 'off';
  state.menuPrivacy = normalized;
  localStorage.setItem('sb-menu-privacy', normalized);
  $$('#menuPrivacySeg .seg').forEach(s => s.classList.toggle('active', s.dataset.value === normalized));
  const hint = $('#menuPrivacyHint');
  if (!hint) return;
  const sample = state.stocks.find(s => s.cost && s.shares) || state.stocks[0];
  const chg = sample ? sample.change : 3.79;
  const sign = chg >= 0 ? '+' : '';
  if (normalized === 'stealth') {
    const code = sample ? stealthShortCode(sample.symbol) : '1579';
    hint.textContent = `预览：${code} ${sign}${chg.toFixed(1)} · 隐去股名与金额`;
  } else if (normalized === 'icon') {
    hint.textContent = '预览：仅图标 · 隐藏文字与托盘金额';
  } else {
    const name = sample ? (sample.name.length > 4 ? sample.name.slice(0, 4) + '…' : sample.name) : '会稽山';
    hint.textContent = `预览：${name} ${sign}${chg.toFixed(2)}%`;
  }
}
$$('#menuPrivacySeg .seg').forEach(seg => seg.addEventListener('click', async () => {
  applyMenuPrivacyUI(seg.dataset.value);
  try { await api.setMenubarPrivacy(state.menuPrivacy); } catch (e) { /* Web 预览忽略 */ }
}));
// 填充固定股票下拉框
function fillFixedSymbolSelect(selected) {
  const sel = $('#fixedSymbolSelect');
  if (!sel) return;
  sel.innerHTML = state.stocks.map(s =>
    `<option value="${s.symbol}" ${s.symbol === selected ? 'selected' : ''}>${s.name} (${s.symbol})</option>`
  ).join('');
}

// Agent API 地址一键复制
$('#apiCopyBtn')?.addEventListener('click', async () => {
  const url = 'http://127.0.0.1:8371';
  try {
    await navigator.clipboard.writeText(url);
    const btn = $('#apiCopyBtn');
    btn.textContent = '已复制 ✓';
    btn.classList.add('copied');
    setTimeout(() => { btn.textContent = '127.0.0.1:8371'; btn.classList.remove('copied'); }, 1800);
    toast('Agent API 地址已复制');
  } catch (e) {
    toast('复制失败，请手动复制：' + url);
  }
});

// 刷新间隔 + 菜单栏/自启开关：保存时统一处理
$('#saveSettingsBtn')?.addEventListener('click', async () => {
  const sec = parseInt($('#refreshSelect')?.value || '10', 10);
  setupAutoRefresh(sec);
  const menubarOn = $('#menuBarSwitch')?.checked ?? true;
  const launchOn = $('#launchSwitch')?.checked ?? false;
  const fixedSymbol = $('#fixedSymbolSelect')?.value || '';
  localStorage.setItem('sb-menubar', String(menubarOn));
  localStorage.setItem('sb-launch', String(launchOn));
  localStorage.setItem('sb-menu-symbol', fixedSymbol);
  // 通知后端：显示开关 + 模式（固定/轮转）+ 隐私模式 + 自动刷新间隔
  try {
    await api.setMenubarDisplay(menubarOn);
    await api.setMenubarMode(state.menuMode, fixedSymbol);
    await api.setMenubarPrivacy(state.menuPrivacy);
    await api.setRefreshInterval(sec);
  } catch (e) { /* Web 预览忽略 */ }
  closeModal('settingsModal');
  toast(`设置已保存 · 每 ${sec} 秒自动刷新`);
});

// 添加股票搜索
const SEARCH_POOL = [
  { symbol: 'sh600519', name: '贵州茅台', market: 'cn' },
  { symbol: 'sz000858', name: '五粮液', market: 'cn' },
  { symbol: 'hk00700', name: '腾讯控股', market: 'hk' },
  { symbol: 'hk09988', name: '阿里巴巴-W', market: 'hk' },
  { symbol: 'us_aapl', name: '苹果', market: 'us' },
  { symbol: 'us_nvda', name: '英伟达', market: 'us' },
  { symbol: 'us_tsla', name: '特斯拉', market: 'us' },
  { symbol: 'us_pltr', name: 'Palantir', market: 'us' },
];
async function renderSearch(kw) {
  const box = $('#searchResults');
  if (!kw.trim()) { box.innerHTML = '<div class="search-hint">输入关键词搜索 A股 / 港股 / 美股</div>'; return; }

  // 优先走后端搜索，失败或 Web 预览走本地词库
  let results = null;
  try {
    const real = await api.searchStocks(kw);
    if (real && real.length) {
      results = real.map(r => ({
        symbol: r.symbol, name: r.name,
        market: (r.market || '').toLowerCase().startsWith('cn') ? 'cn'
              : (r.market || '').toLowerCase().startsWith('hk') ? 'hk' : 'us',
      }));
    }
  } catch (e) { /* 回退本地词库 */ }
  if (!results) results = SEARCH_POOL.filter(s => s.name.includes(kw) || s.symbol.toLowerCase().includes(kw.toLowerCase()));
  if (!results.length) { box.innerHTML = '<div class="search-hint">没有找到匹配的股票</div>'; return; }

  box.innerHTML = results.slice(0, 12).map(s => `
    <div class="search-item" data-symbol="${s.symbol}" data-name="${s.name}" data-market="${s.market}">
      <div><div class="si-name">${s.name}</div><div class="si-code">${s.symbol} · ${MARKET_LABEL[s.market]}</div></div>
      <span class="si-add">+ 添加</span>
    </div>`).join('');
  $$('.search-item').forEach(item => item.addEventListener('click', () => {
    const sym = item.dataset.symbol;
    if (state.stocks.find(s => s.symbol === sym)) { toast('该股票已在列表中'); return; }
    pendingAdd = { symbol: sym, name: item.dataset.name, market: item.dataset.market };
    $('#addSelectedName').textContent = `${item.dataset.name} · ${sym}`;
    const box = $('#addSelected');
    if (box) box.removeAttribute('hidden');
    // 已能拿到实时价的标的，预填成本方便直接录持仓
    const q = quotesCache.find(x => x.symbol === sym);
    $('#addCostInput').placeholder = q && q.price ? `现价 ${fmtPrice(q.price)}` : '例如 195.50';
    $$('.search-item').forEach(el => {
      el.classList.toggle('selected', el === item);
      const tag = el.querySelector('.si-add');
      if (tag) tag.textContent = el === item ? '已选择' : '+ 添加';
    });
    $('#addCostInput').focus();
  }));
}
$('#searchInput')?.addEventListener('input', e => { resetPendingAdd(); renderSearch(e.target.value); });
// 打开「添加股票」弹层（工具栏 ＋ 按钮 / 托盘菜单 / ⌘N 快捷键 共用）
// 确认添加：带成本/股数落库，随后立刻刷新行情与汇总
async function confirmAdd() {
  if (!pendingAdd) return;
  const costRaw = $('#addCostInput').value.trim();
  const sharesRaw = $('#addSharesInput').value.trim();
  const cost = costRaw === '' ? 0 : parseFloat(costRaw);
  const shares = sharesRaw === '' ? 0 : parseFloat(sharesRaw);
  if (!isFinite(cost) || cost < 0) { toast('成本价无效'); return; }
  if (!isFinite(shares) || shares < 0) { toast('股数无效'); return; }
  if (state.stocks.find(x => x.symbol === pendingAdd.symbol)) { toast('该股票已在列表中'); return; }
  const q = quotesCache.find(x => x.symbol === pendingAdd.symbol);
  const added = {
    symbol: pendingAdd.symbol, name: pendingAdd.name, market: pendingAdd.market,
    price: q?.price || 100, change: q?.change_percent || 0,
    cost, shares, session: '',
  };
  state.stocks.push(added);
  try { await api.addStock(added, cost, shares); } catch (e) { /* Web 预览忽略 */ }
  closeModal('addModal');
  $('#searchInput').value = '';
  resetPendingAdd();
  renderList(); renderSummary();
  toast(`已添加 ${added.name}，正在刷新行情…`);
  await refreshQuotes({ silent: true, spinBtn: true });
}

let pendingAdd = null;
function resetPendingAdd() {
  pendingAdd = null;
  const box = $('#addSelected');
  if (box) box.setAttribute('hidden', '');
  const cost = $('#addCostInput'), shares = $('#addSharesInput');
  if (cost) { cost.value = ''; cost.placeholder = '现价自动填入'; }
  if (shares) shares.value = '';
}
function openAddModal() {
  openModal('addModal');
  $('#searchInput').value = '';
  resetPendingAdd();
  renderSearch('');
  $('#searchInput').focus();
}
$('#addStockBtn')?.addEventListener('click', openAddModal);
$('#confirmAddBtn')?.addEventListener('click', confirmAdd);
$('#addSelectedClear')?.addEventListener('click', () => { resetPendingAdd(); renderSearch($('#searchInput').value); });
['addCostInput', 'addSharesInput'].forEach(id => $(`#${id}`)?.addEventListener('keydown', e => {
  if (e.key === 'Enter') { e.preventDefault(); confirmAdd(); }
}));

// ---------- 全局快捷键 ----------
document.addEventListener('keydown', e => {
  const mod = e.metaKey || e.ctrlKey;
  const key = e.key.toLowerCase();
  // ⌘N / ⌘K：添加/搜索股票
  if (mod && (key === 'n' || key === 'k')) {
    e.preventDefault();
    openAddModal();
    return;
  }
  // ⌘R：刷新行情
  if (mod && key === 'r') {
    e.preventDefault();
    refreshQuotes({ spinBtn: true });
    return;
  }
  // ⌘,：设置
  if (mod && key === ',') {
    e.preventDefault();
    openModal('settingsModal');
    return;
  }
  // ⌘1/2/3/4：切换市场（全部/A股/港股/美股）
  if (mod && ['1', '2', '3', '4'].includes(e.key)) {
    e.preventDefault();
    const markets = ['all', 'cn', 'hk', 'us'];
    const m = markets[parseInt(e.key) - 1];
    const tab = document.querySelector(`.tab[data-market="${m}"]`);
    if (tab) tab.click();
    return;
  }
  // ⌘V：切换简洁/详细
  if (mod && key === 'v') {
    e.preventDefault();
    applyViewMode(state.viewMode === 'compact' ? 'detail' : 'compact');
    toast(state.viewMode === 'compact' ? '简洁模式' : '详细模式');
    return;
  }
  // ↑↓ 在列表导航、Enter 打开详情（仅在无弹层时）
  if (!document.querySelector('.modal-backdrop.open') && ['ArrowUp', 'ArrowDown', 'Enter'].includes(e.key)) {
    const rows = $$('.stock-row');
    if (!rows.length) return;
    let idx = rows.findIndex(r => r.classList.contains('keyboard-focus'));
    if (e.key === 'ArrowDown') idx = Math.min(rows.length - 1, idx + 1);
    else if (e.key === 'ArrowUp') idx = Math.max(0, idx - 1);
    else if (e.key === 'Enter' && idx >= 0) { rows[idx].click(); return; }
    rows.forEach(r => r.classList.remove('keyboard-focus'));
    if (rows[idx]) {
      rows[idx].classList.add('keyboard-focus');
      rows[idx].scrollIntoView({ block: 'nearest' });
    }
  }
});
// 首次展示提示（单行精简，显示于顶部安全区不遮挡按钮）
setTimeout(() => toast('⌘K 搜索 · ⌘R 刷新 · ⌘V 切形态'), 1200);

// ---------- 持仓编辑 ----------
let editingSymbol = null;

function openPosition(s) {
  editingSymbol = s.symbol;
  $('#positionTitle').textContent = `编辑 ${s.name} 持仓`;
  $('#positionSub').textContent = `${s.symbol} · 现价 ${fmtPrice(s.price)}`;
  $('#costInput').value = s.cost || '';
  $('#sharesInput').value = s.shares || '';
  updatePositionPreview();
  openModal('positionModal');
  setTimeout(() => $('#costInput').focus(), 100);
}

function updatePositionPreview() {
  const cost = parseFloat($('#costInput').value);
  const shares = parseFloat($('#sharesInput').value);
  const box = $('#positionPreview');
  if (isNaN(cost) || isNaN(shares) || cost <= 0 || shares <= 0) {
    box.textContent = '填写成本价与股数后，实时显示浮动盈亏';
    box.classList.remove('has-value');
    applyPrivacy();
    return;
  }
  const s = state.stocks.find(x => x.symbol === editingSymbol);
  if (!s) return;
  const floatPnl = (s.price - cost) * shares;
  const pct = ((s.price - cost) / cost * 100);
  box.innerHTML = `持仓成本 ${fmtStockMoney(cost * shares, s.market)} · 现价 ${fmtStockMoney(s.price * shares, s.market)}<br>浮动盈亏 <span class="${pnlClass(floatPnl)}">${fmtStockMoney(floatPnl, s.market, true)} (${fmtChange(pct)})</span>`;
  box.classList.add('has-value');
  applyPrivacy();
}

$$('.position-quick-btns button').forEach(btn => btn.addEventListener('click', () => {
  const delta = parseFloat(btn.dataset.adjust);
  const s = state.stocks.find(x => x.symbol === editingSymbol);
  if (!s || !isFinite(delta)) return;
  let cost = parseFloat($('#costInput').value) || 0;
  let shares = parseFloat($('#sharesInput').value) || 0;
  if (delta > 0) {
    // 加仓：按现价成交，成本取加权平均（券商通用口径）
    const fill = s.price || cost;
    cost = (cost * shares + fill * delta) / (shares + delta);
    shares += delta;
  } else {
    // 减仓：成本价不变，股数减少，不为负
    shares = Math.max(0, shares + delta);
  }
  $('#costInput').value = cost ? cost.toFixed(3) : '';
  $('#sharesInput').value = shares || '';
  updatePositionPreview();
}));

$('#costInput')?.addEventListener('input', updatePositionPreview);
$('#sharesInput')?.addEventListener('input', updatePositionPreview);

$('#savePositionBtn')?.addEventListener('click', async () => {
  const cost = parseFloat($('#costInput').value);
  const shares = parseFloat($('#sharesInput').value);
  if (isNaN(cost) || cost < 0) { toast('请输入有效的成本价'); return; }
  if (isNaN(shares) || shares < 0) { toast('请输入有效的股数'); return; }
  const s = state.stocks.find(x => x.symbol === editingSymbol);
  if (!s) return;
  s.cost = cost; s.shares = shares;
  try { await api.updateStock(editingSymbol, cost, shares); } catch (e) { /* 预览模式忽略 */ }
  closeModal('positionModal');
  renderList(); renderSummary();
  toast(cost && shares ? `已保存 ${s.name} 持仓` : `已清除 ${s.name} 持仓`);
});

$('#clearPositionBtn')?.addEventListener('click', async () => {
  $('#costInput').value = '';
  $('#sharesInput').value = '';
  const s = state.stocks.find(x => x.symbol === editingSymbol);
  if (s) { s.cost = 0; s.shares = 0; }
  try { await api.updateStock(editingSymbol, 0, 0); } catch (e) { /* 预览模式忽略 */ }
  closeModal('positionModal');
  renderList(); renderSummary();
  toast('持仓已清除');
});

// ---------- Toast ----------
let toastTimer;
function toast(msg) {
  const t = $('#toast');
  t.textContent = msg; t.classList.add('show');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove('show'), 2200);
}

// ---------- 托盘菜单事件（点击菜单项 → 打开对应 K 线 / 刷新） ----------
function setupTrayListeners() {
  if (!isTauri || !window.__TAURI__?.event) return;
  const { listen } = window.__TAURI__.event;
  // 点击托盘菜单里的某只股票：打开该股票的分时（K 线）详情
  listen('tray-open-stock', (e) => {
    const symbol = e.payload;
    const s = state.stocks.find(x => x.symbol === symbol);
    if (s) openChart(s);
  });
  // 后端定时或托盘静默刷新完成后推送最新行情 → 直接合入并重绘，不弹窗也不重复请求
  listen('quotes-updated', (e) => {
    const quotes = Array.isArray(e.payload) ? e.payload : null;
    if (!quotes || !quotes.length) return;
    lastBackendSyncAt = Date.now();
    if (mergeQuotes(quotes)) {
      renderList();
      renderSummary();
      refreshTime();
      if ($('#chartModal')?.classList.contains('open') && state.chartStock) {
        updateChartHeader(state.chartStock);
      }
      if (state.filter === 'etf') refreshEtf({ silent: true });
    }
  });
  // 托盘菜单「刷新行情」（兼容兜底，静默刷新）
  listen('tray-refresh', () => refreshQuotes({ silent: true }));
  // 托盘菜单「添加股票」
  listen('tray-add-stock', () => openAddModal());
  // 托盘菜单一键切换菜单栏隐私模式 → 同步前端设置 UI
  listen('menubar-privacy-changed', (e) => {
    const mode = typeof e.payload === 'string' ? e.payload : 'off';
    applyMenuPrivacyUI(mode);
  });
  // 从菜单栏打开 → 强制简洁浮窗（主人要求：菜单栏入口 = 简洁模式）
  listen('menubar-open', () => {
    if (state.viewMode !== 'compact') {
      applyViewMode('compact');
      toast('已切回简洁浮窗');
    }
    if (Date.now() - lastBackendSyncAt > autoRefreshSec * 1000) {
      refreshQuotes({ silent: true });
    }
  });
  // Agent 通过 HTTP API 修改持仓后，重新拉取列表并刷新界面
  listen('portfolio-changed', async () => {
    try {
      const saved = await api.listStocks();
      if (saved && saved.length) {
        state.stocks = saved.map(s => ({
          symbol: s.symbol, name: s.name,
          market: (s.market || 'US').toLowerCase().startsWith('cn') ? 'cn'
                : (s.market || 'US').toLowerCase().startsWith('hk') ? 'hk' : 'us',
          price: 0, change: 0, cost: s.cost || 0, shares: s.shares || 0, session: '',
        }));
        const quotes = await api.fetchQuotes(saved);
        if (quotes) mergeQuotes(quotes);
        renderList(); renderSummary();
        toast('持仓已由 Agent 更新');
      }
    } catch (e) { /* 忽略 */ }
  });
}

// ---------- 初始化 ----------
async function init() {
  document.documentElement.dataset.theme = state.theme;
  document.documentElement.dataset.color = state.colorTheme;
  $$('#appearanceSeg .seg').forEach(s => s.classList.toggle('active', s.dataset.value === state.theme));
  $$('#colorThemeSeg .seg').forEach(s => s.classList.toggle('active', s.dataset.value === state.colorTheme));
  $$('#currencySeg .seg').forEach(s => s.classList.toggle('active', s.dataset.value === state.currencyMode));

  // Tauri 环境：拉取实时汇率 + 加载持久化股票列表 + 拉取真实行情
  await refreshRates();
  try {
    const saved = await api.listStocks();
    if (saved && saved.length) {
      state.stocks = saved.map(s => ({
        symbol: s.symbol, name: s.name,
        market: (s.market || 'US').toLowerCase().startsWith('cn') ? 'cn'
              : (s.market || 'US').toLowerCase().startsWith('hk') ? 'hk' : 'us',
        price: 0, change: 0, cost: s.cost || 0, shares: s.shares || 0, session: '',
      }));
      const quotes = await api.fetchQuotes(saved);
      if (quotes) mergeQuotes(quotes);
    }
  } catch (e) { /* 回退到 mock 数据 */ }
  renderList();
  renderSummary();
  refreshTime();

  // 还原刷新间隔 + 开关设置并启动自动刷新
  if ($('#launchSwitch')) $('#launchSwitch').checked = localStorage.getItem('sb-launch') === 'true';
  // 菜单栏设置还原（后端 settings.json 为准，Web 预览用 localStorage 兜底）
  const menuSettings = await api.getMenubarSettings();
  const savedSec = Number(menuSettings?.refreshSecs) || parseInt(localStorage.getItem('sb-refresh') || '10', 10) || 10;
  autoRefreshSec = savedSec;
  if ($('#refreshSelect')) $('#refreshSelect').value = String(savedSec);
  const menubarOn = typeof menuSettings?.display === 'boolean'
    ? menuSettings.display
    : localStorage.getItem('sb-menubar') !== 'false';
  if ($('#menuBarSwitch')) $('#menuBarSwitch').checked = menubarOn;
  state.menuMode = menuSettings?.mode || state.menuMode;
  state.menuSymbol = menuSettings?.symbol || localStorage.getItem('sb-menu-symbol') || '';
  state.menuPrivacy = menuSettings?.privacy || state.menuPrivacy;
  // 把主界面「隐藏金额」状态也同步给后端，防止托盘汇总口径不一致
  api.setHideAmount(privacyHidden).catch(() => {});
  $$('#menuModeSeg .seg').forEach(s => s.classList.toggle('active', s.dataset.value === state.menuMode));
  applyMenuModeUI(state.menuMode);
  applyMenuPrivacyUI(state.menuPrivacy);
  fillFixedSymbolSelect(state.menuSymbol);
  applyViewMode(state.viewMode); // 还原模式并同步窗口尺寸（保证模式与窗口一致）
  setupAutoRefresh(autoRefreshSec);
  setupTrayListeners();
  // 深链预览：?share=portfolio|stock|etf 自动弹出对应分享卡片，privacy=hide 可预览打码效果
  const params = new URLSearchParams(location.search);
  if (params.get('privacy') === 'hide' && !privacyHidden) setPrivacy(true);
  const shareParam = params.get('share');
  if (['portfolio', 'stock', 'etf'].includes(shareParam)) {
    if (shareParam === 'stock') state.chartStock = state.stocks[0];
    const show = () => setTimeout(() => openShareCard(shareParam), 500);
    if (shareParam === 'etf') refreshEtf({ silent: true }).then(show, show);
    else show();
  }
  // 时钟每秒更新改为 30 秒（够用且省资源）
  setInterval(refreshTime, 30000);
  window.addEventListener('resize', () => {
    const modal = $('#chartModal');
    if (modal.classList.contains('open') && state.chartStock) {
      const current = state.chartStock;
      api.fetchChart(current.symbol, current.market).then(real => {
        if (!real || !real.length || !modal.classList.contains('open')) return;
        const pts = real.map(p => ({ price: p.price, avg: p.avg_price, time: p.time }));
        drawChart(pts, current.change >= 0, current.market);
      }).catch(() => {});
    }
  });
}
init();
})();
