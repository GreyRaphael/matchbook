//! # matchcore
//!
//! 高性能、纯 Safe Rust 实现的单线程订单簿与撮合引擎核心库。
//!
//! ## 核心设计
//! - **零第三方运行时依赖**：仅基于 Rust 标准库（Rust 2024 Edition）。
//! - **定长对象池 + `u32` 索引**：通过内部 `Slab` 管理订单与价格档位节点，消除热路径堆分配。
//! - **索引式侵入双向链表**：实现同价位严格 FIFO 排队与 O(1) 撤单/减量。
//! - **静态分发事件回调**：通过泛型 `MarketHandler` 在编译期单态化，空回调零开销。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[allow(dead_code)] // 将在第 3 批 MarketManager 接入后移除
mod book;
mod error;
mod handler;
#[allow(dead_code)] // 将在第 3 批 MarketManager 接入后移除
mod hash;
mod order;
#[allow(dead_code)] // 将在第 3 批 MarketManager 接入后移除
mod slab;
mod types;

pub use book::OrderBook;
pub use error::ErrorCode;
pub use handler::{DefaultHandler, MarketHandler};
pub use order::Order;
pub use types::{
    Level, LevelType, LevelUpdate, OrderId, OrderSide, OrderType, Price, Quantity, Quote, Symbol,
    SymbolId, TimeInForce, UpdateType,
};
