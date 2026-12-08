# matchcore 团队接入指南（GUIDE）

本指南面向在业务服务中使用 `matchcore` 的团队成员，汇总了接入约定、错误处理规范、事件回调顺序与性能调优建议。

---

## 1. 接入前的重要约定

### 1.1 定点数价格与数量（`Price` / `Quantity` 均为 `u64`）

为避免浮点精度误差与比较开销，撮合引擎内部所有价格与数量均使用无符号 64 位整数（`u64`）：
- **接入方应在入口网关做定点数缩放**：例如价格最小变动单位（tick size）为 `0.01` 时将价格统一乘以 `100`；加密货币常用 `10^8`（Satoshi/Gwei 精度）。
- **`OrderId` 必须大于 `0`**：`id == 0` 会被 `validate()` 拒绝并返回 `Err(ErrorCode::OrderIdInvalid)`。
- **`SymbolId` 建议从 `0` 开始连续分配**：`MarketManager` 内部按 `symbol_id as usize` 直接扩容 `Vec`，连续小整数能保证最小内存占用与 O(1) 访问。如果标的 ID 非常稀疏（例如直接用 6 位数股票代码 `600519`），建议业务层建立 `外部代码 -> 内部连续 SymbolId (0..N)` 映射表。

### 1.2 自动撮合开关

- `MarketManager::new()` / `MarketManager::with_handler(...)` **默认关闭自动撮合**（`matching = false`），方便冷启动恢复历史盘口快照后调用 `engine.enable_matching()` 统一撮合。
- 若希望初始化即实时撮合，请链式调用：
  ```rust
  let engine = MarketManager::new().with_matching(true);
  ```

### 1.3 常见订单类型构造速查

```rust
use matchcore::{Order, TimeInForce};

// 1. 普通限价单（GTC）
let limit = Order::buy_limit(1, 0, 50_000, 10);

// 2. IOC / FOK / AON 限价单
let ioc = Order::buy_limit(2, 0, 50_000, 10).with_tif(TimeInForce::Ioc);
let fok = Order::buy_limit(3, 0, 50_000, 10).with_tif(TimeInForce::Fok);
let aon = Order::buy_limit(4, 0, 50_000, 10).with_tif(TimeInForce::Aon);

// 3. 冰山单与完全隐藏单
let iceberg = Order::sell_limit(5, 0, 50_100, 100).with_max_visible_quantity(10);
let hidden  = Order::sell_limit(6, 0, 50_100, 100).with_max_visible_quantity(0);

// 4. 市价单（支持可选滑点上限）
let mkt = Order::buy_market(7, 0, 20).with_slippage(50);

// 5. 止损单 & 追踪止损单（负数为万分比，-500 表示 5%）
let stop = Order::sell_stop(8, 0, 49_000, 10);
let trail = Order::trailing_sell_stop_limit(9, 0, 49_000, 48_900, 10, -500, -100);
```

---

## 2. 错误码与双通道通知规范

`matchcore` 采用 Rust 风格错误处理：所有可失败接口均返回 `Result<(), ErrorCode>`。

- **标的与订单簿操作**（`add_symbol`、`delete_symbol`、`add_order_book`、`delete_order_book`、`execute_order`、`execute_order_at`）：仅通过 `Err(ErrorCode)` 返回失败原因。
- **订单与报价操作**（`add_order`、`reduce_order`、`modify_order`、`mitigate_order`、`replace_order`、`delete_order`、`add_quote`）：失败时会**先调用 `MarketHandler::on_*_failed` 回调**，再返回 `Err(ErrorCode)`。业务层既可以直接用 `?` / `match` 同步处理，也可以由下游审计模块统一收集回调日志。

| 错误码 | 含义 | 常见触发场景 |
| :--- | :--- | :--- |
| `SymbolDuplicate` | 标的重复 | 同一 `SymbolId` 多次调用 `add_symbol` |
| `SymbolNotFound` | 未找到标的 | `delete_symbol` 或未先 `add_symbol` 就 `add_order_book` |
| `OrderBookDuplicate` | 订单簿重复 | 同一 `SymbolId` 多次调用 `add_order_book` |
| `OrderBookNotFound` | 未找到订单簿 | 目标 `symbol_id` 未创建订单簿 |
| `OrderDuplicate` | 订单编号重复 | `add_order` / `add_quote` / `replace_order` 的新 ID 已被活跃挂单占用 |
| `OrderNotFound` | 未找到订单 | 对已成交/已撤销/不存在的订单执行减量、改单、换单、撤单或成交回放 |
| `OrderIdInvalid` | 订单编号无效 | `order.id == 0`、`new_id == 0` 或 `add_quote` 中买卖腿 ID 相同 |
| `OrderTypeInvalid` | 订单类型不支持 | 对非 `Limit` 类型订单调用 `replace_order` |
| `OrderParameterInvalid` | 订单参数非法 | 市价单非 IOC/FOK、限价单设了滑点、止损设了 AON/冰山、追踪步长无效、`add_quote` 买价 `>=` 卖价 |
| `OrderQuantityInvalid` | 订单数量非法 | 数量为 `0` 或 `quantity < leaves_quantity` |

---

## 3. 事件回调顺序与语义

实现 [`MarketHandler`](../src/handler.rs) 时，典型回调顺序如下：

1. **普通限价挂单（未立即成交）**：
   `on_add_order` → `on_add_level`（或 `on_update_level`）→ `on_update_order_book`
2. **立即成交订单**：
   - `on_add_order(&incoming)`
   - 对每笔对手成交：`on_execute_order(&maker, price, qty)` → （maker 更新/删除：`on_update_order` 或 `on_delete_order`，及对应的 `on_update_level` / `on_delete_level` + `on_update_order_book`）→ `on_execute_order(&incoming, price, qty)`
   - 若 `incoming` 全部成交或为未全部成交的 `IOC`/`FOK`：`on_delete_order(&incoming)`；否则剩余部分入簿并触发档位更新回调。
3. **做市商双边报价（`add_quote`）**：
   - 原子前置校验全部通过后：
   - `on_add_quote(&quote)`
   - 买腿：`on_add_order(&bid_order)` → 立即撮合或入簿回调
   - 卖腿：`on_add_order(&ask_order)` → 立即撮合或入簿回调
   - 最后统一收尾撮合（若开启自动撮合）并重置撮合价。
   - **若任意前置校验失败**：仅触发一次 `on_add_quote_failed(&quote, err)`，不会触发 `on_add_quote` 或 `on_add_order`，保证绝不产生单边挂单或自成交。

---

## 4. 改单与在途保护（`modify_order` vs `mitigate_order`）

- **`modify_order(id, new_price, new_quantity)`**：直接将订单价格改为 `new_price`，且 `quantity` 和 `leaves_quantity` 均重置为 `new_quantity`。适合普通场景。
- **`mitigate_order(id, new_price, new_quantity)`**：实现 **In-Flight Mitigation（IFM）**。假设订单原本委托 `100` 手，在改单指令到达前已成交 `20` 手，此时用户发来目标总量 `60` 手的改单：
  - `mitigate_order` 会计算 `new_leaves = 60 - 20 = 40` 手；
  - 若目标总量 `<= 20`（例如 `15`），则 `new_leaves = 0` 直接撤单，彻底避免超额成交。

---

## 5. 生产环境编译与线程模型建议

- **线程模型**：`MarketManager` 为单线程无锁设计（非 `Send`/`Sync` 无需锁同步）。推荐每个交易品种分片或撮合核心绑定**独占物理核心（CPU Pinning）**，通过 SPSC 无锁环形队列（如 `ringbuf` / `rtrb`）接收上游网关指令并向行情发布线程投递事件。
- **Release 编译参数**：本仓库 `Cargo.toml` 已预设：
  ```toml
  [profile.release]
  opt-level = 3
  lto = "fat"
  codegen-units = 1
  panic = "abort"
  ```
  在面向固定服务器部署压测时，可配合 `RUSTFLAGS="-C target-cpu=native"` 启用本地 AVX2/BMI2 指令集进一步降低延迟。
