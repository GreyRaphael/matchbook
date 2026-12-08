//! 核心领域基础类型定义。
//!
//! 包含标的（[`Symbol`]）、订单方向（[`OrderSide`]）、订单类型（[`OrderType`]）、
//! 有效时间类型（[`TimeInForce`]）、价格档位（[`Level`]）、档位变更（[`LevelUpdate`]）
//! 以及双边报价（[`Quote`]）等结构体与枚举。

use std::fmt;

use crate::order::Order;

/// 标的唯一标识（建议从 `0` 开始连续分配，以获得 `Vec` 直接下标定位的 O(1) 性能）。
pub type SymbolId = u32;

/// 订单唯一标识（必须大于 `0`）。
pub type OrderId = u64;

/// 价格类型（定点数整数，例如将实际价格乘以 10_000 或 100_000_000 表示，避免浮点误差）。
pub type Price = u64;

/// 数量类型（定点数整数）。
pub type Quantity = u64;

/// 交易标的（合约 / 证券）定义。
///
/// 内部使用固定 16 字节数组保存标的简称，零堆分配且支持 `Copy`。
#[derive(Clone, Copy, Eq)]
pub struct Symbol {
    /// 标的编号。
    pub id: SymbolId,
    name: [u8; 16],
    len: u8,
}

impl Symbol {
    /// 创建一个新的交易标的。
    ///
    /// 若 `name` 的 UTF-8 字节长度超过 16 字节，将按 UTF-8 字符边界安全截断至不超过 16 字节。
    #[must_use]
    pub fn new(id: SymbolId, name: &str) -> Self {
        let mut buf = [0u8; 16];
        let mut end = name.len().min(buf.len());
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        buf[..end].copy_from_slice(&name.as_bytes()[..end]);
        Self {
            id,
            name: buf,
            len: end as u8,
        }
    }

    /// 获取标的编号。
    #[inline]
    #[must_use]
    pub const fn id(&self) -> SymbolId {
        self.id
    }

    /// 获取标的简称。
    #[inline]
    #[must_use]
    pub fn name(&self) -> &str {
        // SAFETY 替代：构造时已确保 `len <= 16` 且落在 UTF-8 字符边界。
        std::str::from_utf8(&self.name[..self.len as usize]).unwrap_or("")
    }
}

impl PartialEq for Symbol {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.name() == other.name()
    }
}

impl fmt::Debug for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Symbol")
            .field("id", &self.id)
            .field("name", &self.name())
            .finish()
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Symbol(id={}, name={})", self.id, self.name())
    }
}

/// 订单买卖方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderSide {
    /// 买单（Buy / Bid）。
    Buy,
    /// 卖单（Sell / Ask）。
    Sell,
}

impl fmt::Display for OrderSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Buy => f.write_str("BUY"),
            Self::Sell => f.write_str("SELL"),
        }
    }
}

/// 订单类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderType {
    /// 市价单：按当前盘口最优价立即撮合，未成交部分立即撤销。
    Market,
    /// 限价单：按指定价格或更优价格撮合，剩余部分挂单等待（GTC/AON）或撤销（IOC/FOK）。
    Limit,
    /// 止损市价单：触发止损价后自动转为市价单撮合。
    Stop,
    /// 止损限价单：触发止损价后自动转为限价单撮合/挂单。
    StopLimit,
    /// 追踪止损单：止损触发价随市场最优价按绝对值或万分比步进动态移动，触发后转为市价单。
    TrailingStop,
    /// 追踪止损限价单：触发价与限价联动随市场动态移动，触发后转为限价单。
    TrailingStopLimit,
}

impl fmt::Display for OrderType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Market => "MARKET",
            Self::Limit => "LIMIT",
            Self::Stop => "STOP",
            Self::StopLimit => "STOP-LIMIT",
            Self::TrailingStop => "TRAILING-STOP",
            Self::TrailingStopLimit => "TRAILING-STOP-LIMIT",
        };
        f.write_str(s)
    }
}

/// 订单有效时间类型（Time in Force）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeInForce {
    /// Good-Till-Cancelled：有效直至全部成交或主动撤单。
    Gtc,
    /// Immediate-Or-Cancel：立即成交尽可能多的数量，剩余未成交部分立刻撤销。
    Ioc,
    /// Fill-Or-Kill：必须立即全部成交，否则整单撤销。
    Fok,
    /// All-Or-None：必须整单一次性全额成交；若当前无法满足全额成交，则继续保留在订单簿中等待。
    Aon,
}

impl fmt::Display for TimeInForce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Gtc => "GTC",
            Self::Ioc => "IOC",
            Self::Fok => "FOK",
            Self::Aon => "AON",
        };
        f.write_str(s)
    }
}

/// 价格档位所属盘口方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LevelType {
    /// 买盘档位（Bid）。
    Bid,
    /// 卖盘档位（Ask）。
    Ask,
}

impl fmt::Display for LevelType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bid => f.write_str("BID"),
            Self::Ask => f.write_str("ASK"),
        }
    }
}

/// 价格档位变更事件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpdateType {
    /// 无变化。
    None,
    /// 新增价格档位。
    Add,
    /// 已有价格档位数量/订单数更新。
    Update,
    /// 价格档位清空并删除。
    Delete,
}

impl fmt::Display for UpdateType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::None => "NONE",
            Self::Add => "ADD",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
        };
        f.write_str(s)
    }
}

/// 订单簿上的单个价格档位汇总信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// 档位方向（买盘或卖盘）。
    pub level_type: LevelType,
    /// 档位价格。
    pub price: Price,
    /// 档位总委托剩余量（可见量 + 隐藏量）。
    pub total_volume: Quantity,
    /// 档位隐藏量（来自 Hidden / Iceberg 订单）。
    pub hidden_volume: Quantity,
    /// 档位可见量（对外盘口披露数量）。
    pub visible_volume: Quantity,
    /// 当前档位包含的挂单笔数。
    pub orders: usize,
}

impl Level {
    /// 创建一个数量为 0 的空价格档位。
    #[inline]
    #[must_use]
    pub const fn new(level_type: LevelType, price: Price) -> Self {
        Self {
            level_type,
            price,
            total_volume: 0,
            hidden_volume: 0,
            visible_volume: 0,
            orders: 0,
        }
    }

    /// 是否为买盘档位。
    #[inline]
    #[must_use]
    pub const fn is_bid(&self) -> bool {
        matches!(self.level_type, LevelType::Bid)
    }

    /// 是否为卖盘档位。
    #[inline]
    #[must_use]
    pub const fn is_ask(&self) -> bool {
        matches!(self.level_type, LevelType::Ask)
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Level(type={}, price={}, total={}, hidden={}, visible={}, orders={})",
            self.level_type,
            self.price,
            self.total_volume,
            self.hidden_volume,
            self.visible_volume,
            self.orders
        )
    }
}

/// 价格档位变更快照，用于通知外部行情订阅方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelUpdate {
    /// 变更类型（新增 / 更新 / 删除）。
    pub update_type: UpdateType,
    /// 变更后的档位数据快照（删除时保留删除前的价格等元信息且数量已归零）。
    pub level: Level,
    /// 本次变更是否发生在最优价（Top of Book）。
    pub top: bool,
}

impl LevelUpdate {
    /// 构造一个档位变更快照。
    #[inline]
    #[must_use]
    pub const fn new(update_type: UpdateType, level: Level, top: bool) -> Self {
        Self {
            update_type,
            level,
            top,
        }
    }
}

impl fmt::Display for LevelUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "LevelUpdate(type={}, level={}, top={})",
            self.update_type, self.level, self.top
        )
    }
}

/// 做市商双边报价请求（同时包含一笔买单和一笔卖单）。
///
/// 通过 `MarketManager::add_quote` 提交时具备原子前置校验语义：
/// 任一单据参数非法、ID 冲突、订单簿不存在或买价大于等于卖价，都会在执行前整笔拒绝。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quote {
    /// 双边报价自身编号。
    pub id: u64,
    /// 拆分的买方限价单编号（必须大于 `0` 且与 `ask_order_id` 不同）。
    pub bid_order_id: OrderId,
    /// 拆分的卖方限价单编号（必须大于 `0` 且与 `bid_order_id` 不同）。
    pub ask_order_id: OrderId,
    /// 目标交易标的编号。
    pub symbol_id: SymbolId,
    /// 买入报价价格（必须严格小于 `ask_price`）。
    pub bid_price: Price,
    /// 卖出报价价格（必须严格大于 `bid_price`）。
    pub ask_price: Price,
    /// 买入报价数量（必须大于 `0`）。
    pub bid_quantity: Quantity,
    /// 卖出报价数量（必须大于 `0`）。
    pub ask_quantity: Quantity,
}

impl Quote {
    /// 创建一笔双边报价。
    #[allow(clippy::too_many_arguments)]
    #[inline]
    #[must_use]
    pub const fn new(
        id: u64,
        bid_order_id: OrderId,
        ask_order_id: OrderId,
        symbol_id: SymbolId,
        bid_price: Price,
        ask_price: Price,
        bid_quantity: Quantity,
        ask_quantity: Quantity,
    ) -> Self {
        Self {
            id,
            bid_order_id,
            ask_order_id,
            symbol_id,
            bid_price,
            ask_price,
            bid_quantity,
            ask_quantity,
        }
    }

    /// 转换为买方 GTC 限价单。
    #[inline]
    #[must_use]
    pub const fn bid_order(&self) -> Order {
        Order::buy_limit(
            self.bid_order_id,
            self.symbol_id,
            self.bid_price,
            self.bid_quantity,
        )
    }

    /// 转换为卖方 GTC 限价单。
    #[inline]
    #[must_use]
    pub const fn ask_order(&self) -> Order {
        Order::sell_limit(
            self.ask_order_id,
            self.symbol_id,
            self.ask_price,
            self.ask_quantity,
        )
    }
}

impl fmt::Display for Quote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Quote(id={}, bid_order_id={}, ask_order_id={}, symbol={}, bid={}@{}, ask={}@{})",
            self.id,
            self.bid_order_id,
            self.ask_order_id,
            self.symbol_id,
            self.bid_quantity,
            self.bid_price,
            self.ask_quantity,
            self.ask_price
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_truncates_safely_at_utf8_boundary() {
        let sym = Symbol::new(1, "BTCUSDT_PERPETUAL_LONG");
        assert_eq!(sym.id(), 1);
        assert_eq!(sym.name(), "BTCUSDT_PERPETUA");

        // 5 个中文字符共 15 字节 + 第 6 个中文字符 3 字节 -> 安全截断至 15 字节
        let zh = Symbol::new(2, "黄金期货主力合约");
        assert_eq!(zh.name(), "黄金期货主");
        assert!(zh.name().len() <= 16);
    }

    #[test]
    fn quote_generates_limit_orders() {
        let q = Quote::new(100, 101, 102, 1, 99, 101, 10, 20);
        let bid = q.bid_order();
        let ask = q.ask_order();
        assert!(bid.is_buy() && bid.is_limit() && bid.id == 101 && bid.price == 99);
        assert!(ask.is_sell() && ask.is_limit() && ask.id == 102 && ask.price == 101);
    }
}
