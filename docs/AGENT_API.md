# Stockbar Studio · Agent HTTP API

供 AI agent（Claude Code / Alma / Cursor 等）通过 HTTP 读取行情与持仓数据。

- **地址**：`http://127.0.0.1:8371`（仅本机回环，不对外暴露）
- **方法**：仅 `GET`
- **返回**：JSON
- **启动**：随桌面应用自动启动（应用运行时才可访问）

## 端点一览

| 方法 | 端点 | 说明 |
|---|---|---|
| GET | `/health` | 健康检查 |
| GET | `/api/stocks` | 自选股列表（含成本、股数） |
| GET | `/api/quotes` | 所有自选股实时行情 |
| GET | `/api/portfolio` | 持仓汇总（市值、浮盈、日盈亏） |
| GET | `/api/rates` | 实时汇率（USD/CNY、HKD/CNY） |
| GET | `/api/etf` | 宽基 ETF 看板（成交额、放量倍数、主动净买入） |
| GET | `/api/chart?symbol=us_aapl` | 个股分时数据 |
| GET | `/api/search?q=苹果` | 搜索股票 |
| **POST** | `/api/position` | **修改持仓**（成本价、股数） |
| **POST** | `/api/stocks` | **添加自选股**（可同时带持仓） |
| **POST** | `/api/stocks/remove` | **删除自选股** |

> 写操作成功后会即时同步到 App 界面（无需重启），并持久化到本地 `stocks.json`。

## 示例

### 健康检查
```bash
curl http://127.0.0.1:8371/health
# {"ok":true,"service":"stockbar-studio"}
```

### 自选股列表
```bash
curl http://127.0.0.1:8371/api/stocks
# {"count":7,"stocks":[{"id":"sh513130","symbol":"sh513130","name":"恒生科技ETF华泰柏瑞","market":"cn","cost":0.42,"shares":65000}, ...]}
```

### 实时行情
```bash
curl http://127.0.0.1:8371/api/quotes
# {"count":7,"quotes":[{"symbol":"us_aapl","price":341.43,"change_percent":-1.2,"session":"","updated_at":"..."}, ...]}
```

### 持仓汇总
```bash
curl http://127.0.0.1:8371/api/portfolio
# {"day_pnl":19550.8,"float_pnl":165870.2,"market_value":747293.5,"total":747293.5}
```

### 汇率
```bash
curl http://127.0.0.1:8371/api/rates
# {"usd_cny":6.6804,"hkd_cny":0.8531,"updated_at":"2026-12-11 14:21:01"}
```

### 宽基 ETF 看板（国家队动向）
```bash
curl http://127.0.0.1:8371/api/etf
# {"date":"2026-12-12","time":"14:05","state":"trading","progress":0.71,
#  "amount":4.2e10,"baseline":3.5e10,"ratio":1.20,"net":8.1e8,"weighted_change":0.35,
#  "rows":[{"symbol":"sh510300","name":"沪深300ETF华泰柏瑞","index_name":"沪深300","core":true,
#           "amount":4.4e9,"ratio":1.18,"active_net":3.2e8,"sparkline":[...]}, ...]}
```
金额单位均为元。`state`：`pre` 盘前 / `trading` 交易中 / `closed` 已收盘或休市。
`ratio` = 核心池合计成交额 ÷（20 日均额合计 × 同时点进度），盘中与历史同时刻可比。
`net`（主动净买入）= Σ (外盘 − 内盘) ÷ (外盘 + 内盘) × 成交额，是逐笔成交方向的推算，
**不是资金净流入或基金申赎**；`core=false` 的行业/跨境 ETF 仅作对照，不计入合计。
结论均为量价推测，不构成对任何机构当日交易的确认。

### 分时数据
```bash
curl 'http://127.0.0.1:8371/api/chart?symbol=us_aapl'
# {"symbol":"us_aapl","market":"us","count":120,"points":[{"time":"04:00","price":...}, ...]}
```

### 搜索股票
```bash
curl 'http://127.0.0.1:8371/api/search?q=%E8%8B%B9%E6%9E%9C'
# {"count":3,"results":[{"symbol":"us_aapl","name":"苹果","market":"US"}, ...]}
```

## Agent 使用建议

- 数据来自免费公开接口（新浪 / 腾讯 / Yahoo），可能有延迟，仅供个人参考。
- 若应用未运行，端口不可访问；确保菜单栏小牛图标存在。
- 端口写死为 8371，如被占用会在应用日志中提示绑定失败。
- 响应带 `Access-Control-Allow-Origin: *`，方便浏览器端 agent 调用。

## 错误响应

失败时返回 JSON `{"error": "..."}`，HTTP 状态码：
- `400` 参数缺失
- `404` 端点不存在
- `405` 非 GET 方法
- `502` 上游数据源失败

## 🤖 MCP 接入（magpie / Alma）

除 HTTP API 外，应用还暴露了 **MCP (JSON-RPC 2.0 Streamable HTTP)** 端点：

- **地址**：`http://127.0.0.1:8371/mcp`
- **协议**：MCP 2025-03-26，无状态 Streamable HTTP（POST JSON-RPC）
- 提供 9 个工具：`get_quotes` / `get_portfolio` / `get_stocks` / `get_rates` / `get_chart` / `search_stocks` / `update_position` / `add_stock` / `remove_stock`

### magpie 注入

已写入 `~/.config/magpie/library.json` 的 `mcp` 数组：

```json
{ "name": "stockbar", "transport": "http", "url": "http://127.0.0.1:8371/mcp", "agents": ["alma"], "local": true }
```

重启 magpie 后生效；工具以 `stockbar__<tool>` 形式出现在 hub 中。

### 验证

```bash
curl -X POST http://127.0.0.1:8371/mcp -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```
