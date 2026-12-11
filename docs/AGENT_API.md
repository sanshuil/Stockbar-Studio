# Stockbar Studio · Agent HTTP API

供 AI agent（Claude Code / Alma / Cursor 等）通过 HTTP 读取行情与持仓数据。

- **地址**：`http://127.0.0.1:8371`（仅本机回环，不对外暴露）
- **方法**：仅 `GET`
- **返回**：JSON
- **启动**：随桌面应用自动启动（应用运行时才可访问）

## 端点一览

| 端点 | 说明 |
|---|---|
| `GET /health` | 健康检查 |
| `GET /api/stocks` | 自选股列表（含成本、股数） |
| `GET /api/quotes` | 所有自选股实时行情 |
| `GET /api/portfolio` | 持仓汇总（市值、浮盈、日盈亏） |
| `GET /api/rates` | 实时汇率（USD/CNY、HKD/CNY） |
| `GET /api/chart?symbol=us_aapl` | 个股分时数据 |
| `GET /api/search?q=苹果` | 搜索股票 |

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
