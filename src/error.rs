//! 撮合引擎错误码定义。

use std::fmt;

/// 撮合引擎操作返回的状态错误码。
///
/// 在 `matchbook` 中，所有可能失败的操作都会返回 `Result<(), ErrorCode>`；
/// 对于订单与报价相关操作，在返回 `Err(code)` 的同时也会触发
/// `MarketHandler` 对应的失败回调（如 `on_add_order_failed`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// 标的代码（SymbolId）重复。
    SymbolDuplicate,
    /// 未找到对应的标的（Symbol）。
    SymbolNotFound,
    /// 该标的对应的订单簿已存在。
    OrderBookDuplicate,
    /// 未找到对应的订单簿（OrderBook）。
    OrderBookNotFound,
    /// 订单编号（OrderId）重复。
    OrderDuplicate,
    /// 未找到对应的订单（Order）。
    OrderNotFound,
    /// 订单编号无效（例如等于 0，或双边报价中买卖单 ID 相同）。
    OrderIdInvalid,
    /// 订单类型不支持当前操作（例如对非限价单执行 `modify_order`、`mitigate_order` 或 `replace_order`）。
    OrderTypeInvalid,
    /// 订单参数非法（如滑点/TIF/冰山参数冲突，或双边报价买价大于等于卖价）。
    OrderParameterInvalid,
    /// 订单数量非法（如数量为 0 或剩余量大于总委托量）。
    OrderQuantityInvalid,
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let desc = match self {
            Self::SymbolDuplicate => "标的代码重复 (SYMBOL_DUPLICATE)",
            Self::SymbolNotFound => "未找到对应标的 (SYMBOL_NOT_FOUND)",
            Self::OrderBookDuplicate => "订单簿已存在 (ORDER_BOOK_DUPLICATE)",
            Self::OrderBookNotFound => "未找到对应订单簿 (ORDER_BOOK_NOT_FOUND)",
            Self::OrderDuplicate => "订单编号重复 (ORDER_DUPLICATE)",
            Self::OrderNotFound => "未找到对应订单 (ORDER_NOT_FOUND)",
            Self::OrderIdInvalid => "订单编号无效 (ORDER_ID_INVALID)",
            Self::OrderTypeInvalid => "订单类型不支持该操作 (ORDER_TYPE_INVALID)",
            Self::OrderParameterInvalid => "订单参数非法 (ORDER_PARAMETER_INVALID)",
            Self::OrderQuantityInvalid => "订单数量非法 (ORDER_QUANTITY_INVALID)",
        };
        f.write_str(desc)
    }
}

impl std::error::Error for ErrorCode {}

#[cfg(test)]
mod tests {
    use super::ErrorCode;

    #[test]
    fn error_display_and_std_error() {
        let err: &dyn std::error::Error = &ErrorCode::OrderBookNotFound;
        assert!(err.to_string().contains("ORDER_BOOK_NOT_FOUND"));
    }
}
