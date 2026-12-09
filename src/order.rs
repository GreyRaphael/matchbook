//! 订单定义、语义化构造器与合法性校验。

use std::fmt;

use crate::error::ErrorCode;
use crate::types::{OrderId, OrderSide, OrderType, Price, Quantity, SymbolId, TimeInForce};

/// 撮合引擎订单结构。
///
/// 支持市价单、限价单、止损单、止损限价单、追踪止损单及追踪止损限价单，
/// 并支持 `GTC`/`IOC`/`FOK`/`AON` 有效时间策略、冰山/隐藏单与市价滑点保护。
///
/// 推荐使用 [`Order::buy_limit`]、[`Order::sell_market`] 等语义化构造器配合链式方法创建：
///
/// ```
/// use matchbook::{Order, TimeInForce};
///
/// let order = Order::buy_limit(1, 0, 100, 50)
///     .with_tif(TimeInForce::Ioc);
/// assert!(order.is_buy() && order.is_ioc());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    /// 订单唯一编号（必须大于 `0`）。
    pub id: OrderId,
    /// 目标标的编号。
    pub symbol_id: SymbolId,
    /// 订单类型。
    pub order_type: OrderType,
    /// 买卖方向。
    pub side: OrderSide,
    /// 限价价格（市价单或止损市价单撮合前为 `0`）。
    pub price: Price,
    /// 止损触发价格（仅止损类订单使用）。
    pub stop_price: Price,
    /// 原始委托总量。
    pub quantity: Quantity,
    /// 累计已成交数量。
    pub executed_quantity: Quantity,
    /// 当前尚未成交的剩余数量。
    pub leaves_quantity: Quantity,
    /// 有效时间类型。
    pub time_in_force: TimeInForce,
    /// 最大公开可见数量：
    /// - `>= leaves_quantity`：普通显式订单（默认 `u64::MAX`）
    /// - `== 0`：完全隐藏单（Hidden）
    /// - `< leaves_quantity`：冰山单（Iceberg）
    pub max_visible_quantity: Quantity,
    /// 市价/止损市价单滑点保护值（`u64::MAX` 表示不限制滑点）。
    pub slippage: Quantity,
    /// 追踪止损距市场价的距离：
    /// - 正数：绝对价格距离
    /// - 负数：万分比距离（`-1` 表示 `0.01%`，`-10000` 表示 `100%`）
    pub trailing_distance: i64,
    /// 追踪止损触发价移动的最小步长（正负含义与 `trailing_distance` 一致）。
    pub trailing_step: i64,
}

impl Order {
    /// 通用订单构造函数。
    #[allow(clippy::too_many_arguments)]
    #[inline]
    #[must_use]
    pub const fn new(
        id: OrderId,
        symbol_id: SymbolId,
        order_type: OrderType,
        side: OrderSide,
        price: Price,
        stop_price: Price,
        quantity: Quantity,
        time_in_force: TimeInForce,
        max_visible_quantity: Quantity,
        slippage: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self {
            id,
            symbol_id,
            order_type,
            side,
            price,
            stop_price,
            quantity,
            executed_quantity: 0,
            leaves_quantity: quantity,
            time_in_force,
            max_visible_quantity,
            slippage,
            trailing_distance,
            trailing_step,
        }
    }

    // ---- 链式配置方法 ----

    /// 设置订单有效时间类型（Time in Force）。
    #[inline]
    #[must_use]
    pub const fn with_tif(mut self, tif: TimeInForce) -> Self {
        self.time_in_force = tif;
        self
    }

    /// 设置最大公开可见数量（设为 `0` 即隐藏单，小于 `quantity` 即冰山单）。
    #[inline]
    #[must_use]
    pub const fn with_max_visible_quantity(mut self, max_visible_quantity: Quantity) -> Self {
        self.max_visible_quantity = max_visible_quantity;
        self
    }

    /// 设置市价/止损市价单的最大允许滑点。
    #[inline]
    #[must_use]
    pub const fn with_slippage(mut self, slippage: Quantity) -> Self {
        self.slippage = slippage;
        self
    }

    // ---- 语义化便捷构造器 ----

    /// 构造市价单（默认 `IOC`、无滑点限制）。
    #[inline]
    #[must_use]
    pub const fn market(
        id: OrderId,
        symbol_id: SymbolId,
        side: OrderSide,
        quantity: Quantity,
    ) -> Self {
        Self::new(
            id,
            symbol_id,
            OrderType::Market,
            side,
            0,
            0,
            quantity,
            TimeInForce::Ioc,
            u64::MAX,
            u64::MAX,
            0,
            0,
        )
    }

    /// 构造市价买单。
    #[inline]
    #[must_use]
    pub const fn buy_market(id: OrderId, symbol_id: SymbolId, quantity: Quantity) -> Self {
        Self::market(id, symbol_id, OrderSide::Buy, quantity)
    }

    /// 构造市价卖单。
    #[inline]
    #[must_use]
    pub const fn sell_market(id: OrderId, symbol_id: SymbolId, quantity: Quantity) -> Self {
        Self::market(id, symbol_id, OrderSide::Sell, quantity)
    }

    /// 构造限价单（默认 `GTC`、全部可见）。
    #[inline]
    #[must_use]
    pub const fn limit(
        id: OrderId,
        symbol_id: SymbolId,
        side: OrderSide,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::new(
            id,
            symbol_id,
            OrderType::Limit,
            side,
            price,
            0,
            quantity,
            TimeInForce::Gtc,
            u64::MAX,
            u64::MAX,
            0,
            0,
        )
    }

    /// 构造限价买单。
    #[inline]
    #[must_use]
    pub const fn buy_limit(
        id: OrderId,
        symbol_id: SymbolId,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::limit(id, symbol_id, OrderSide::Buy, price, quantity)
    }

    /// 构造限价卖单。
    #[inline]
    #[must_use]
    pub const fn sell_limit(
        id: OrderId,
        symbol_id: SymbolId,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::limit(id, symbol_id, OrderSide::Sell, price, quantity)
    }

    /// 构造止损市价单（默认 `GTC`）。
    #[inline]
    #[must_use]
    pub const fn stop(
        id: OrderId,
        symbol_id: SymbolId,
        side: OrderSide,
        stop_price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::new(
            id,
            symbol_id,
            OrderType::Stop,
            side,
            0,
            stop_price,
            quantity,
            TimeInForce::Gtc,
            u64::MAX,
            u64::MAX,
            0,
            0,
        )
    }

    /// 构造止损买单。
    #[inline]
    #[must_use]
    pub const fn buy_stop(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::stop(id, symbol_id, OrderSide::Buy, stop_price, quantity)
    }

    /// 构造止损卖单。
    #[inline]
    #[must_use]
    pub const fn sell_stop(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::stop(id, symbol_id, OrderSide::Sell, stop_price, quantity)
    }

    /// 构造止损限价单（默认 `GTC`）。
    #[inline]
    #[must_use]
    pub const fn stop_limit(
        id: OrderId,
        symbol_id: SymbolId,
        side: OrderSide,
        stop_price: Price,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::new(
            id,
            symbol_id,
            OrderType::StopLimit,
            side,
            price,
            stop_price,
            quantity,
            TimeInForce::Gtc,
            u64::MAX,
            u64::MAX,
            0,
            0,
        )
    }

    /// 构造止损限价买单。
    #[inline]
    #[must_use]
    pub const fn buy_stop_limit(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::stop_limit(id, symbol_id, OrderSide::Buy, stop_price, price, quantity)
    }

    /// 构造止损限价卖单。
    #[inline]
    #[must_use]
    pub const fn sell_stop_limit(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self::stop_limit(id, symbol_id, OrderSide::Sell, stop_price, price, quantity)
    }

    /// 构造追踪止损单（默认 `GTC`）。
    #[inline]
    #[must_use]
    pub const fn trailing_stop(
        id: OrderId,
        symbol_id: SymbolId,
        side: OrderSide,
        stop_price: Price,
        quantity: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self::new(
            id,
            symbol_id,
            OrderType::TrailingStop,
            side,
            0,
            stop_price,
            quantity,
            TimeInForce::Gtc,
            u64::MAX,
            u64::MAX,
            trailing_distance,
            trailing_step,
        )
    }

    /// 构造追踪止损买单。
    #[inline]
    #[must_use]
    pub const fn trailing_buy_stop(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        quantity: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self::trailing_stop(
            id,
            symbol_id,
            OrderSide::Buy,
            stop_price,
            quantity,
            trailing_distance,
            trailing_step,
        )
    }

    /// 构造追踪止损卖单。
    #[inline]
    #[must_use]
    pub const fn trailing_sell_stop(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        quantity: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self::trailing_stop(
            id,
            symbol_id,
            OrderSide::Sell,
            stop_price,
            quantity,
            trailing_distance,
            trailing_step,
        )
    }

    /// 构造追踪止损限价单（默认 `GTC`）。
    #[allow(clippy::too_many_arguments)]
    #[inline]
    #[must_use]
    pub const fn trailing_stop_limit(
        id: OrderId,
        symbol_id: SymbolId,
        side: OrderSide,
        stop_price: Price,
        price: Price,
        quantity: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self::new(
            id,
            symbol_id,
            OrderType::TrailingStopLimit,
            side,
            price,
            stop_price,
            quantity,
            TimeInForce::Gtc,
            u64::MAX,
            u64::MAX,
            trailing_distance,
            trailing_step,
        )
    }

    /// 构造追踪止损限价买单。
    #[inline]
    #[must_use]
    pub const fn trailing_buy_stop_limit(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        price: Price,
        quantity: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self::trailing_stop_limit(
            id,
            symbol_id,
            OrderSide::Buy,
            stop_price,
            price,
            quantity,
            trailing_distance,
            trailing_step,
        )
    }

    /// 构造追踪止损限价卖单。
    #[inline]
    #[must_use]
    pub const fn trailing_sell_stop_limit(
        id: OrderId,
        symbol_id: SymbolId,
        stop_price: Price,
        price: Price,
        quantity: Quantity,
        trailing_distance: i64,
        trailing_step: i64,
    ) -> Self {
        Self::trailing_stop_limit(
            id,
            symbol_id,
            OrderSide::Sell,
            stop_price,
            price,
            quantity,
            trailing_distance,
            trailing_step,
        )
    }

    // ---- 属性查询辅助 ----

    /// 当前隐藏剩余数量。
    #[inline]
    #[must_use]
    pub const fn hidden_quantity(&self) -> Quantity {
        self.leaves_quantity
            .saturating_sub(self.max_visible_quantity)
    }

    /// 当前可见剩余数量。
    #[inline]
    #[must_use]
    pub fn visible_quantity(&self) -> Quantity {
        self.leaves_quantity.min(self.max_visible_quantity)
    }

    /// 是否为市价单。
    #[inline]
    #[must_use]
    pub const fn is_market(&self) -> bool {
        matches!(self.order_type, OrderType::Market)
    }

    /// 是否为限价单。
    #[inline]
    #[must_use]
    pub const fn is_limit(&self) -> bool {
        matches!(self.order_type, OrderType::Limit)
    }

    /// 是否为止损单。
    #[inline]
    #[must_use]
    pub const fn is_stop(&self) -> bool {
        matches!(self.order_type, OrderType::Stop)
    }

    /// 是否为止损限价单。
    #[inline]
    #[must_use]
    pub const fn is_stop_limit(&self) -> bool {
        matches!(self.order_type, OrderType::StopLimit)
    }

    /// 是否为追踪止损单。
    #[inline]
    #[must_use]
    pub const fn is_trailing_stop(&self) -> bool {
        matches!(self.order_type, OrderType::TrailingStop)
    }

    /// 是否为追踪止损限价单。
    #[inline]
    #[must_use]
    pub const fn is_trailing_stop_limit(&self) -> bool {
        matches!(self.order_type, OrderType::TrailingStopLimit)
    }

    /// 是否为买单。
    #[inline]
    #[must_use]
    pub const fn is_buy(&self) -> bool {
        matches!(self.side, OrderSide::Buy)
    }

    /// 是否为卖单。
    #[inline]
    #[must_use]
    pub const fn is_sell(&self) -> bool {
        matches!(self.side, OrderSide::Sell)
    }

    /// 是否为 GTC 订单。
    #[inline]
    #[must_use]
    pub const fn is_gtc(&self) -> bool {
        matches!(self.time_in_force, TimeInForce::Gtc)
    }

    /// 是否为 IOC 订单。
    #[inline]
    #[must_use]
    pub const fn is_ioc(&self) -> bool {
        matches!(self.time_in_force, TimeInForce::Ioc)
    }

    /// 是否为 FOK 订单。
    #[inline]
    #[must_use]
    pub const fn is_fok(&self) -> bool {
        matches!(self.time_in_force, TimeInForce::Fok)
    }

    /// 是否为 AON 订单。
    #[inline]
    #[must_use]
    pub const fn is_aon(&self) -> bool {
        matches!(self.time_in_force, TimeInForce::Aon)
    }

    /// 是否为完全隐藏单。
    #[inline]
    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        self.max_visible_quantity == 0
    }

    /// 是否启用了冰山/隐藏可见量限制。
    #[inline]
    #[must_use]
    pub const fn is_iceberg(&self) -> bool {
        self.max_visible_quantity < u64::MAX
    }

    /// 是否设置了市价滑点限制。
    #[inline]
    #[must_use]
    pub const fn is_slippage(&self) -> bool {
        self.slippage < u64::MAX
    }

    /// 校验订单各参数组合是否合法。
    ///
    /// # Errors
    /// 当订单 ID 为 0、数量非法或参数组合冲突时，返回对应的 [`ErrorCode`]。
    pub fn validate(&self) -> Result<(), ErrorCode> {
        if self.id == 0 {
            return Err(ErrorCode::OrderIdInvalid);
        }

        if self.quantity < self.leaves_quantity || self.leaves_quantity == 0 {
            return Err(ErrorCode::OrderQuantityInvalid);
        }

        if self.is_market() && ((!self.is_ioc() && !self.is_fok()) || self.is_iceberg()) {
            return Err(ErrorCode::OrderParameterInvalid);
        }

        if self.is_limit() && self.is_slippage() {
            return Err(ErrorCode::OrderParameterInvalid);
        }

        if (self.is_stop() || self.is_trailing_stop()) && (self.is_aon() || self.is_iceberg()) {
            return Err(ErrorCode::OrderParameterInvalid);
        }

        if (self.is_stop_limit() || self.is_trailing_stop_limit()) && self.is_slippage() {
            return Err(ErrorCode::OrderParameterInvalid);
        }

        if self.is_trailing_stop() || self.is_trailing_stop_limit() {
            if self.trailing_distance == 0 {
                return Err(ErrorCode::OrderParameterInvalid);
            }
            if self.trailing_distance > 0 {
                if self.trailing_step < 0 || self.trailing_step >= self.trailing_distance {
                    return Err(ErrorCode::OrderParameterInvalid);
                }
            } else {
                if !(-10000..=-1).contains(&self.trailing_distance) {
                    return Err(ErrorCode::OrderParameterInvalid);
                }
                if self.trailing_step > 0 || self.trailing_step <= self.trailing_distance {
                    return Err(ErrorCode::OrderParameterInvalid);
                }
            }
        }

        Ok(())
    }
}

impl fmt::Display for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Order(id={}, symbol={}, type={}, side={}, price={}, stop_price={}, qty={}, exec={}, leaves={}, tif={}",
            self.id,
            self.symbol_id,
            self.order_type,
            self.side,
            self.price,
            self.stop_price,
            self.quantity,
            self.executed_quantity,
            self.leaves_quantity,
            self.time_in_force
        )?;
        if self.is_trailing_stop() || self.is_trailing_stop_limit() {
            write!(
                f,
                ", trailing_distance={}, trailing_step={}",
                self.trailing_distance, self.trailing_step
            )?;
        }
        if self.is_hidden() || self.is_iceberg() {
            write!(f, ", max_visible={}", self.max_visible_quantity)?;
        }
        if self.is_slippage() {
            write!(f, ", slippage={}", self.slippage)?;
        }
        f.write_str(")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_validate_rules() {
        assert_eq!(
            Order::buy_limit(0, 1, 100, 10).validate(),
            Err(ErrorCode::OrderIdInvalid)
        );
        assert_eq!(
            Order::buy_limit(1, 1, 100, 0).validate(),
            Err(ErrorCode::OrderQuantityInvalid)
        );
        assert_eq!(
            Order::buy_market(1, 1, 10)
                .with_tif(TimeInForce::Gtc)
                .validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
        assert_eq!(
            Order::buy_market(1, 1, 10)
                .with_max_visible_quantity(5)
                .validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
        assert_eq!(
            Order::buy_limit(1, 1, 100, 10).with_slippage(2).validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
        assert_eq!(
            Order::buy_stop(1, 1, 100, 10)
                .with_tif(TimeInForce::Aon)
                .validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
        assert_eq!(
            Order::buy_stop_limit(1, 1, 100, 105, 10)
                .with_slippage(1)
                .validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );

        // 追踪止损绝对/百分比校验（含 -10000 边界）
        assert!(
            Order::trailing_buy_stop(1, 1, 100, 10, 10, 5)
                .validate()
                .is_ok()
        );
        assert!(
            Order::trailing_sell_stop_limit(2, 1, 90, 80, 10, -10000, -500)
                .validate()
                .is_ok()
        );
        assert_eq!(
            Order::trailing_buy_stop(3, 1, 100, 10, 0, 0).validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
        assert_eq!(
            Order::trailing_buy_stop(4, 1, 100, 10, 10, 10).validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
        assert_eq!(
            Order::trailing_buy_stop(5, 1, 100, 10, -10001, -100).validate(),
            Err(ErrorCode::OrderParameterInvalid)
        );
    }

    #[test]
    fn hidden_and_visible_quantity() {
        let mut iceberg = Order::buy_limit(1, 0, 100, 50).with_max_visible_quantity(10);
        assert_eq!(iceberg.visible_quantity(), 10);
        assert_eq!(iceberg.hidden_quantity(), 40);

        iceberg.leaves_quantity = 6;
        assert_eq!(iceberg.visible_quantity(), 6);
        assert_eq!(iceberg.hidden_quantity(), 0);
    }
}
