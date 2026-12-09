# 更新日志（Changelog）

本项目遵循 [语义化版本规范（Semantic Versioning）](https://semver.org/lang/zh-CN/)。

## [0.1.2] - 2026-12-09

### 变更
- **项目更名为 `matchbook`**：因 `matchcore` 在 crates.io 上已被占用，包名、库名、文档与示例中的引用统一更名为 `matchbook`，公开 API 与行为无变化；`use matchcore::...` 需改为 `use matchbook::...`。

## [0.1.1] - 2026-12-09

### 问题修复
- **修复 `match_book` 手动撮合 FIFO 跳单**：撮合双边挂单时仅推进已完全消耗一侧的队列索引，保证同价位严格时间优先（FIFO）。
- **修复 FOK / AON 及无滑点市价 FOK 成交价**：新进 FOK / AON 订单改为按对手盘各挂单档位实际价格逐笔成交并同步刷新市场成交价，消除无滑点市价 FOK 出现 `u64::MAX` / `0` 成交价的问题。
- **统一全成交删单回调状态并限制非限价单改单**：全成交摘单统一通过减量路径完成，确保 `on_delete_order` 回调中 `leaves_quantity == 0`；对非限价单调用 `modify_order` / `mitigate_order` 时返回 `ErrorCode::OrderTypeInvalid`。
- **优化删簿清理性能与删标的级联语义**：`delete_order_book` 改为直接遍历该订单簿 6 组档位树实现零分配 O(该标的档位数 + 挂单数) 清理并补发 `on_delete_order` 回调；`delete_symbol` 自动级联清理关联订单簿。
- **加固 `FastHasher::write_u64` 哈希混入**：通过 `fmix64(self.state ^ i)` 保留前序哈希状态，在保持单 `u64` 键零开销等价的同时防止复合键覆写碰撞。

## [0.1.0] - 2026-12-08

### 新增特性
- **Rust 2024 纯库实现**：零第三方运行时依赖（仅依赖标准库 `std`），全局 `#![forbid(unsafe_code)]`。
- **高性能核心引擎架构**：
  - 定长对象池 `Slab<T>` + `u32` 槽位索引替代裸指针分配，消除热路径堆内存分配；
  - 同价位索引式侵入双向链表实现严格价格优先、时间优先（FIFO）及 O(1) 撤单/减量；
  - `BTreeMap<Price, u32>` + 最优档位缓存（Top-of-Book Cache）与多档位深度快照导出；
  - MurmurHash3 `fmix64` 自定义 `FastHasher` 搭配标准库 SIMD SwissTable；
  - 泛型静态分发 `MarketManager<H: MarketHandler>`，空回调零开销内联消除。
- **完备订单类型与策略支持**：
  - 支持 `Market`、`Limit`、`Stop`、`StopLimit`、`TrailingStop`、`TrailingStopLimit` 六类订单；
  - 支持 `GTC`、`IOC`、`FOK`、`AON`、冰山单（Iceberg）、隐藏单（Hidden）、市价滑点保护（Slippage）；
  - 支持 `reduce_order`、`modify_order`、`mitigate_order`（In-Flight Mitigation）、`replace_order`（原子 ID 校验替换）、`delete_order`、`execute_order` / `execute_order_at`；
  - 支持做市商原子化双边报价 `add_quote`（前置校验买价 `<` 卖价、订单簿存在、双腿 ID 独立且未占用，防自成交与单边挂单污染）。
- **Rust 风格双通道错误处理**：全量可失败 API 返回 `Result<(), ErrorCode>`，订单与报价操作同步触发 `MarketHandler::on_*_failed`。
- **示例、测试与中文文档**：
  - 6 个可运行示例（`examples/01_quickstart.rs` ~ `examples/06_benchmark_throughput.rs`）；
  - 单元测试（10 项）、全场景撮合集成测试（17 项）、Quote 专项测试（3 项）及 20,000 步随机流不变量校验；
  - 完整中文 `README.md`、`docs/ARCHITECTURE.md`、`docs/GUIDE.md` 与零警告 rustdoc。
