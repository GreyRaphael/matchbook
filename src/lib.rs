//! # matchbook
//!
//! 高性能、纯 Safe Rust 实现的单线程订单簿与撮合引擎核心库。
//!
//! ## 核心设计
//! - **零第三方运行时依赖**：仅基于 Rust 标准库（Rust 2024 Edition）。
//! - **定长对象池 + `u32` 索引**：通过内部 `Slab` 管理订单与价格档位节点，消除热路径堆分配。
//! - **索引式侵入双向链表**：实现同价位严格 FIFO 排队与 O(1) 撤单/减量。
//! - **静态分发事件回调**：通过泛型 [`MarketHandler`] 在编译期单态化，空回调零开销。
//!
//! ## 核心入口类型
//! - [`MarketManager`]：撮合引擎总入口，管理标的、订单簿、下单、改单、撤单及原子双边报价。
//! - [`OrderBook`]：单标的订单簿，支持最优买卖档位、价差及多档行情深度快照查询。
//! - [`Order`] / [`Quote`]：语义化委托单与双边报价构造器。
//! - [`MarketHandler`] / [`DefaultHandler`]：事件回调订阅接口与零开销默认实现。
//! - [`ErrorCode`]：统一错误码。
//!
//! ## 快速开始
//!
//! ```
//! use matchbook::{MarketManager, Order, Symbol};
//!
//! let mut engine = MarketManager::new().with_matching(true);
//! let sym = Symbol::new(0, "BTCUSDT");
//! engine.add_symbol(sym).unwrap();
//! engine.add_order_book(sym).unwrap();
//!
//! engine.add_order(Order::sell_limit(1, 0, 100, 10)).unwrap();
//! engine.add_order(Order::buy_limit(2, 0, 100, 4)).unwrap();
//!
//! assert_eq!(engine.order_book(0).unwrap().best_ask().unwrap().total_volume, 6);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod book;
mod error;
mod handler;
mod hash;
mod manager;
mod order;
mod slab;
mod types;

pub use book::OrderBook;
pub use error::ErrorCode;
pub use handler::{DefaultHandler, MarketHandler};
pub use manager::MarketManager;
pub use order::Order;
pub use types::{
    Level, LevelType, LevelUpdate, OrderId, OrderSide, OrderType, Price, Quantity, Quote, Symbol,
    SymbolId, TimeInForce, UpdateType,
};
