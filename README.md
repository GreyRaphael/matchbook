# matchcore

[![Rust Edition](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](#)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-std%20only-brightgreen.svg)](#)
[![Safe Rust](https://img.shields.io/badge/unsafe-forbidden-blue.svg)](#)

**`matchcore`** 是一个基于 **Rust 2024 Edition** 实现的高性能、单线程订单簿与撮合引擎核心库（`#![forbid(unsafe_code)]`、零第三方运行时依赖）。

其核心设计吸收了超低延迟撮合引擎（CppTrader）的经典数据结构思想，并用纯 Safe Rust 重构为**索引式对象池 + 侵入式双向链表 + SIMD SwissTable + B-Tree 价位树 + 编译期静态分发回调**，兼顾极致的单线程吞吐性能与团队友好的强类型 API。

---

## 核心特性

- **零外部运行时依赖 & 100% Safe Rust**：仅依赖标准库 `std`，全局禁用 `unsafe`，零供应链负担，极速编译。
- **高性能核心数据结构**：
  - `Slab<T>` 定长对象池 + `u32` 槽位索引替代裸指针分配；
  - 同价位基于 `u32` 索引的侵入式双向链表，实现 O(1) 撤单/减量与严格 FIFO 排队；
  - `BTreeMap<Price, u32>` + 最优档位缓存（Top-of-Book Cache），高缓存命中率且最优价撮合 O(1)；
  - MurmurHash3 `fmix64` 自定义 [`FastHasher`] 搭配标准库 SwissTable，实现均摊 O(1) 全局订单索引；
  - 泛型 `MarketManager<H: MarketHandler>` 静态分发回调，未实现回调在编译期彻底内联消除。
- **完备的订单与业务语义**：
  - 支持 **Market / Limit / Stop / StopLimit / TrailingStop / TrailingStopLimit** 全部 6 类订单；
  - 支持 **GTC / IOC / FOK / AON** 有效时间策略；
  - 支持 **Hidden / Iceberg（冰山单）**、**Slippage（市价滑点保护）**、**In-Flight Mitigation（IFM 防超额改单）**、**Replace（安全撤旧换新）**；
  - 支持 **原子化做市商双边报价 `add_quote`**：前置校验买价 `<` 卖价、订单簿存在、双腿 ID 独立且未重复后才受理并触发两次 `on_add_order`，杜绝自成交与单边挂单污染。
- **Rust 风格错误处理 + 事件回调双通道**：所有可能失败的引擎操作均返回 `Result<(), ErrorCode>`，同时触发 `MarketHandler::on_*_failed` 回调通知下游订阅方。

---

## 快速接入

在团队项目的 `Cargo.toml` 中通过路径或 Git 引入：

```toml
[dependencies]
matchcore = { path = "../matchcore" }
```

### Quickstart 示例

```rust
use matchcore::{MarketManager, Order, Symbol};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 创建撮合引擎（默认零开销空处理器）并开启自动撮合
    let mut engine = MarketManager::new().with_matching(true);

    // 注册交易标的与订单簿（建议 SymbolId 从 0 开始连续分配）
    let btc = Symbol::new(0, "BTCUSDT");
    engine.add_symbol(btc)?;
    engine.add_order_book(btc)?;

    // 挂入买/卖限价单并触发撮合
    engine.add_order(Order::sell_limit(1, 0, 50_100, 10))?;
    engine.add_order(Order::buy_limit(2, 0, 50_100, 4))?;

    // 读取盘口最优档位与深度
    let book = engine.order_book(0).unwrap();
    println!("最优卖一: {:?}", book.best_ask());
    Ok(())
}
```

---

## 单线程性能实测

在本仓库自带基准程序 `examples/06_benchmark_throughput.rs`（`cargo run --release --example 06_benchmark_throughput`，`rustc 1.100.1`，开启 `lto = "fat"`、`codegen-units = 1`、`panic = "abort"`）上的实测结果：

| 压测场景 | 总操作数 | 耗时 | 单线程吞吐 | 单操作平均耗时 | 采样分位延迟（含计时开销） |
| :--- | ---: | ---: | ---: | ---: | :--- |
| 基准 1：100 档深度限价挂单 + 即时撤单 | 1,000,000 | 0.072 s | **13,866,467 ops/s** | **72.1 ns/op** | — |
| 基准 2：混合撮合负载（55% 限价 / 15% 市价 / 20% 撤单 / 5% 改单 / 5% 双边报价） | 1,000,000 | 0.138 s | **7,266,756 ops/s** | **137.6 ns/op** | P50 = 136 ns / P99 = 408 ns |

---

## 示例索引（`examples/`）

所有示例均包含详细中文注释，可直接运行：

| 示例 | 说明 | 运行命令 |
| :--- | :--- | :--- |
| [`01_quickstart.rs`](examples/01_quickstart.rs) | 最小完整流程与买卖 5 档深度展示 | `cargo run --example 01_quickstart` |
| [`02_custom_handler.rs`](examples/02_custom_handler.rs) | 自定义 `MarketHandler` 订阅成交、档位与失败通知 | `cargo run --example 02_custom_handler` |
| [`03_order_types.rs`](examples/03_order_types.rs) | IOC / FOK / AON / 冰山单 / 隐藏单 / 滑点 / 追踪止损 | `cargo run --example 03_order_types` |
| [`04_order_lifecycle.rs`](examples/04_order_lifecycle.rs) | `reduce` / `modify` / `mitigate` / `replace` / `delete` | `cargo run --example 04_order_lifecycle` |
| [`05_market_maker_quote.rs`](examples/05_market_maker_quote.rs) | 做市商双边报价 `add_quote` 与原子拒绝拦截 | `cargo run --example 05_market_maker_quote` |
| [`06_benchmark_throughput.rs`](examples/06_benchmark_throughput.rs) | 百万次操作吞吐量与分位延迟基准压测 | `cargo run --release --example 06_benchmark_throughput` |

---

## 文档导航

- 架构设计与数据结构详解：[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- 团队业务接入指南与最佳实践：[docs/GUIDE.md](docs/GUIDE.md)
- 本地生成并浏览 API 文档：`cargo doc --no-deps --open`

## 测试与质量检查

```bash
cargo test --all-targets
cargo test --doc
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```
