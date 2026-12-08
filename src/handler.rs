//! 市场事件回调 Trait（[`MarketHandler`]）定义。
//!
//! 撮合引擎通过静态泛型参数 `MarketManager<H: MarketHandler>` 调用事件回调，
//! 在编译期完成单态化内联：未覆写的空回调将被编译器彻底消除，零虚函数分发开销。

use crate::book::OrderBook;
use crate::error::ErrorCode;
use crate::order::Order;
use crate::types::{Level, OrderId, Price, Quantity, Quote, Symbol};

/// 撮合引擎市场事件处理接口。
///
/// 所有回调方法均提供默认空实现，调用方只需按需实现自己关心的事件
/// （例如仅关注成交与失败回调）。
pub trait MarketHandler {
    // ---- 标的事件 ----

    /// 新增标的成功时触发。
    #[inline]
    fn on_add_symbol(&mut self, _symbol: &Symbol) {}

    /// 删除标的成功时触发。
    #[inline]
    fn on_delete_symbol(&mut self, _symbol: &Symbol) {}

    // ---- 订单簿事件 ----

    /// 新增订单簿成功时触发。
    #[inline]
    fn on_add_order_book(&mut self, _order_book: &OrderBook) {}

    /// 订单簿盘口发生更新时触发（`top` 表示本次变更是否涉及最优买卖档位）。
    #[inline]
    fn on_update_order_book(&mut self, _order_book: &OrderBook, _top: bool) {}

    /// 删除订单簿时触发。
    #[inline]
    fn on_delete_order_book(&mut self, _order_book: &OrderBook) {}

    // ---- 价格档位事件 ----

    /// 订单簿新增价格档位时触发。
    #[inline]
    fn on_add_level(&mut self, _order_book: &OrderBook, _level: &Level, _top: bool) {}

    /// 订单簿已有价格档位数量变化时触发。
    #[inline]
    fn on_update_level(&mut self, _order_book: &OrderBook, _level: &Level, _top: bool) {}

    /// 订单簿价格档位清空删除时触发。
    #[inline]
    fn on_delete_level(&mut self, _order_book: &OrderBook, _level: &Level, _top: bool) {}

    // ---- 订单事件 ----

    /// 新订单被引擎受理时触发（早于立即撮合与入簿）。
    #[inline]
    fn on_add_order(&mut self, _order: &Order) {}

    /// 订单状态更新时触发（例如部分减量、改价、止损单激活转换或追踪价格移动）。
    #[inline]
    fn on_update_order(&mut self, _order: &Order) {}

    /// 订单全部成交完成、主动撤单或 IOC/FOK/止损空市场被撤销时触发。
    #[inline]
    fn on_delete_order(&mut self, _order: &Order) {}

    /// 下单失败时触发。
    #[inline]
    fn on_add_order_failed(&mut self, _order: &Order, _error: ErrorCode) {}

    /// 订单减量失败时触发。
    #[inline]
    fn on_reduce_order_failed(&mut self, _id: OrderId, _quantity: Quantity, _error: ErrorCode) {}

    /// 改单或 In-Flight Mitigation 失败时触发。
    #[inline]
    fn on_modify_order_failed(
        &mut self,
        _id: OrderId,
        _new_price: Price,
        _new_quantity: Quantity,
        _error: ErrorCode,
    ) {
    }

    /// 换单（Replace）失败时触发。
    #[inline]
    fn on_replace_order_failed(
        &mut self,
        _id: OrderId,
        _new_id: OrderId,
        _new_price: Price,
        _new_quantity: Quantity,
        _error: ErrorCode,
    ) {
    }

    /// 撤单失败时触发。
    #[inline]
    fn on_delete_order_failed(&mut self, _id: OrderId, _error: ErrorCode) {}

    // ---- 成交事件 ----

    /// 订单产生成交时触发（每笔撮合成交会分别对吃单方与挂单方各回调一次）。
    #[inline]
    fn on_execute_order(&mut self, _order: &Order, _price: Price, _quantity: Quantity) {}

    // ---- 双边报价事件 ----

    /// 双边报价通过前置原子校验并受理时触发（随后分别触发买单和卖单的 `on_add_order`）。
    #[inline]
    fn on_add_quote(&mut self, _quote: &Quote) {}

    /// 双边报价校验失败被整笔拒绝时触发。
    #[inline]
    fn on_add_quote_failed(&mut self, _quote: &Quote, _error: ErrorCode) {}
}

/// 默认零开销空事件处理器（Zero-Sized Type）。
///
/// 不需要事件通知、仅通过订单簿状态查询结果的场景下，使用 `MarketManager::new()`
/// 即可默认采用该处理器，所有回调都会在编译期被优化消除。
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultHandler;

impl MarketHandler for DefaultHandler {}
