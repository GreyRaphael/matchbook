//! 订单簿（OrderBook）实现。
//!
//! 每个交易标的对应一个独立的 `OrderBook`，内部维护 6 组价格档位有序树：
//! - 普通限价买卖盘（`bids` / `asks`）
//! - 止损单买卖盘（`buy_stop` / `sell_stop`）
//! - 追踪止损单买卖盘（`trailing_buy_stop` / `trailing_sell_stop`）
//!
//! 价格档位使用 `BTreeMap<Price, u32>` 存储并通过缓存最优档位实现撮合主路径 O(1) 访问；
//! 每个档位内部通过基于 `u32` 索引的侵入式双向链表维护订单 FIFO 队列，实现 O(1) 挂单、减量与撤单。

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Bound;

use crate::order::Order;
use crate::slab::{NONE, Slab};
use crate::types::{Level, LevelType, LevelUpdate, Price, Quantity, Symbol, UpdateType};

/// 订单池中的侵入式双向链表节点。
#[derive(Debug, Clone, Copy)]
pub(crate) struct OrderNode {
    pub(crate) order: Order,
    pub(crate) prev: u32,
    pub(crate) next: u32,
    pub(crate) level_idx: u32,
}

impl OrderNode {
    #[inline]
    pub(crate) const fn new(order: Order) -> Self {
        Self {
            order,
            prev: NONE,
            next: NONE,
            level_idx: NONE,
        }
    }
}

/// 价格档位池中的档位节点，持有档位聚合信息及同价位 FIFO 队列头尾索引。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LevelNode {
    pub(crate) level: Level,
    pub(crate) head: u32,
    pub(crate) tail: u32,
}

impl LevelNode {
    #[inline]
    pub(crate) const fn new(level_type: LevelType, price: Price) -> Self {
        Self {
            level: Level::new(level_type, price),
            head: NONE,
            tail: NONE,
        }
    }
}

/// 内部档位树分类标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BookTreeKind {
    Bid,
    Ask,
    BuyStop,
    SellStop,
    TrailingBuyStop,
    TrailingSellStop,
}

impl BookTreeKind {
    #[inline]
    const fn level_type(self) -> LevelType {
        match self {
            Self::Bid | Self::SellStop | Self::TrailingSellStop => LevelType::Bid,
            Self::Ask | Self::BuyStop | Self::TrailingBuyStop => LevelType::Ask,
        }
    }

    #[inline]
    const fn is_descending_best(self) -> bool {
        matches!(self, Self::Bid | Self::SellStop | Self::TrailingSellStop)
    }
}

/// 单个交易标的的订单簿。
///
/// 按价格优先、时间优先（FIFO）组织限价单、止损单及追踪止损单，
/// 并对外提供只读盘口档位与深度查询接口。
#[derive(Debug)]
pub struct OrderBook {
    symbol: Symbol,
    pub(crate) level_pool: Slab<LevelNode>,

    // 限价盘口
    bids: BTreeMap<Price, u32>,
    asks: BTreeMap<Price, u32>,
    best_bid: Option<(Price, u32)>,
    best_ask: Option<(Price, u32)>,

    // 止损盘口
    buy_stop: BTreeMap<Price, u32>,
    sell_stop: BTreeMap<Price, u32>,
    best_buy_stop: Option<(Price, u32)>,
    best_sell_stop: Option<(Price, u32)>,

    // 追踪止损盘口
    trailing_buy_stop: BTreeMap<Price, u32>,
    trailing_sell_stop: BTreeMap<Price, u32>,
    best_trailing_buy_stop: Option<(Price, u32)>,
    best_trailing_sell_stop: Option<(Price, u32)>,

    // 市场成交价与撮合价格跟踪
    pub(crate) last_bid_price: Price,
    pub(crate) last_ask_price: Price,
    pub(crate) matching_bid_price: Price,
    pub(crate) matching_ask_price: Price,
    pub(crate) trailing_bid_price: Price,
    pub(crate) trailing_ask_price: Price,
}

impl OrderBook {
    /// 为指定标的创建一个空订单簿。
    #[must_use]
    pub(crate) fn new(symbol: Symbol) -> Self {
        Self {
            symbol,
            level_pool: Slab::with_capacity(256),
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            best_bid: None,
            best_ask: None,
            buy_stop: BTreeMap::new(),
            sell_stop: BTreeMap::new(),
            best_buy_stop: None,
            best_sell_stop: None,
            trailing_buy_stop: BTreeMap::new(),
            trailing_sell_stop: BTreeMap::new(),
            best_trailing_buy_stop: None,
            best_trailing_sell_stop: None,
            last_bid_price: 0,
            last_ask_price: u64::MAX,
            matching_bid_price: 0,
            matching_ask_price: u64::MAX,
            trailing_bid_price: 0,
            trailing_ask_price: u64::MAX,
        }
    }

    // ---- 公开只读接口 ----

    /// 获取该订单簿所属的交易标的。
    #[inline]
    #[must_use]
    pub const fn symbol(&self) -> &Symbol {
        &self.symbol
    }

    /// 订单簿（含限价与止损档位）是否为空。
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 获取订单簿当前所有活跃价格档位的总数量。
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.bids.len()
            + self.asks.len()
            + self.buy_stop.len()
            + self.sell_stop.len()
            + self.trailing_buy_stop.len()
            + self.trailing_sell_stop.len()
    }

    /// 获取买盘活跃价格档位数量。
    #[inline]
    #[must_use]
    pub fn bids_count(&self) -> usize {
        self.bids.len()
    }

    /// 获取卖盘活跃价格档位数量。
    #[inline]
    #[must_use]
    pub fn asks_count(&self) -> usize {
        self.asks.len()
    }

    /// 获取最优买一档位。
    #[inline]
    #[must_use]
    pub fn best_bid(&self) -> Option<&Level> {
        self.best_bid.map(|(_, idx)| &self.level_pool[idx].level)
    }

    /// 获取最优卖一档位。
    #[inline]
    #[must_use]
    pub fn best_ask(&self) -> Option<&Level> {
        self.best_ask.map(|(_, idx)| &self.level_pool[idx].level)
    }

    /// 获取最优买止损档位。
    #[inline]
    #[must_use]
    pub fn best_buy_stop(&self) -> Option<&Level> {
        self.best_buy_stop
            .map(|(_, idx)| &self.level_pool[idx].level)
    }

    /// 获取最优卖止损档位。
    #[inline]
    #[must_use]
    pub fn best_sell_stop(&self) -> Option<&Level> {
        self.best_sell_stop
            .map(|(_, idx)| &self.level_pool[idx].level)
    }

    /// 获取最优追踪买止损档位。
    #[inline]
    #[must_use]
    pub fn best_trailing_buy_stop(&self) -> Option<&Level> {
        self.best_trailing_buy_stop
            .map(|(_, idx)| &self.level_pool[idx].level)
    }

    /// 获取最优追踪卖止损档位。
    #[inline]
    #[must_use]
    pub fn best_trailing_sell_stop(&self) -> Option<&Level> {
        self.best_trailing_sell_stop
            .map(|(_, idx)| &self.level_pool[idx].level)
    }

    /// 按价格精确查询买盘档位。
    #[inline]
    #[must_use]
    pub fn bid_level(&self, price: Price) -> Option<&Level> {
        self.bids
            .get(&price)
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按价格精确查询卖盘档位。
    #[inline]
    #[must_use]
    pub fn ask_level(&self, price: Price) -> Option<&Level> {
        self.asks
            .get(&price)
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按触发价精确查询买止损档位。
    #[inline]
    #[must_use]
    pub fn buy_stop_level(&self, price: Price) -> Option<&Level> {
        self.buy_stop
            .get(&price)
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按触发价精确查询卖止损档位。
    #[inline]
    #[must_use]
    pub fn sell_stop_level(&self, price: Price) -> Option<&Level> {
        self.sell_stop
            .get(&price)
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按触发价精确查询追踪买止损档位。
    #[inline]
    #[must_use]
    pub fn trailing_buy_stop_level(&self, price: Price) -> Option<&Level> {
        self.trailing_buy_stop
            .get(&price)
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按触发价精确查询追踪卖止损档位。
    #[inline]
    #[must_use]
    pub fn trailing_sell_stop_level(&self, price: Price) -> Option<&Level> {
        self.trailing_sell_stop
            .get(&price)
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按价格从高到低遍历买盘所有档位（买一优先）。
    pub fn bids(&self) -> impl Iterator<Item = &Level> {
        self.bids
            .values()
            .rev()
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 按价格从低到高遍历卖盘所有档位（卖一优先）。
    pub fn asks(&self) -> impl Iterator<Item = &Level> {
        self.asks.values().map(|&idx| &self.level_pool[idx].level)
    }

    /// 遍历买止损所有档位（触发价从低到高）。
    pub fn buy_stop_levels(&self) -> impl Iterator<Item = &Level> {
        self.buy_stop
            .values()
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 遍历卖止损所有档位（触发价从高到低）。
    pub fn sell_stop_levels(&self) -> impl Iterator<Item = &Level> {
        self.sell_stop
            .values()
            .rev()
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 遍历追踪买止损所有档位（触发价从低到高）。
    pub fn trailing_buy_stop_levels(&self) -> impl Iterator<Item = &Level> {
        self.trailing_buy_stop
            .values()
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 遍历追踪卖止损所有档位（触发价从高到低）。
    pub fn trailing_sell_stop_levels(&self) -> impl Iterator<Item = &Level> {
        self.trailing_sell_stop
            .values()
            .rev()
            .map(|&idx| &self.level_pool[idx].level)
    }

    /// 计算当前盘口买卖价差（若买卖盘均非空且未交叉）。
    #[inline]
    #[must_use]
    pub fn spread(&self) -> Option<Price> {
        match (self.best_bid, self.best_ask) {
            (Some((bid, _)), Some((ask, _))) if ask >= bid => Some(ask - bid),
            _ => None,
        }
    }

    /// 导出前 `max_levels` 档买卖盘口快照 `(bids, asks)`。
    #[must_use]
    pub fn depth(&self, max_levels: usize) -> (Vec<Level>, Vec<Level>) {
        let bids = self.bids().take(max_levels).copied().collect();
        let asks = self.asks().take(max_levels).copied().collect();
        (bids, asks)
    }

    /// 获取最近一笔买方成交价（尚未成交时返回 `None`）。
    #[inline]
    #[must_use]
    pub const fn last_bid_price(&self) -> Option<Price> {
        if self.last_bid_price == 0 {
            None
        } else {
            Some(self.last_bid_price)
        }
    }

    /// 获取最近一笔卖方成交价（尚未成交时返回 `None`）。
    #[inline]
    #[must_use]
    pub const fn last_ask_price(&self) -> Option<Price> {
        if self.last_ask_price == u64::MAX {
            None
        } else {
            Some(self.last_ask_price)
        }
    }

    // ---- 内部档位索引与维护接口 ----

    #[inline]
    pub(crate) fn best_idx(&self, kind: BookTreeKind) -> Option<(Price, u32)> {
        match kind {
            BookTreeKind::Bid => self.best_bid,
            BookTreeKind::Ask => self.best_ask,
            BookTreeKind::BuyStop => self.best_buy_stop,
            BookTreeKind::SellStop => self.best_sell_stop,
            BookTreeKind::TrailingBuyStop => self.best_trailing_buy_stop,
            BookTreeKind::TrailingSellStop => self.best_trailing_sell_stop,
        }
    }

    #[inline]
    fn tree_parts(
        &mut self,
        kind: BookTreeKind,
    ) -> (&mut BTreeMap<Price, u32>, &mut Option<(Price, u32)>) {
        match kind {
            BookTreeKind::Bid => (&mut self.bids, &mut self.best_bid),
            BookTreeKind::Ask => (&mut self.asks, &mut self.best_ask),
            BookTreeKind::BuyStop => (&mut self.buy_stop, &mut self.best_buy_stop),
            BookTreeKind::SellStop => (&mut self.sell_stop, &mut self.best_sell_stop),
            BookTreeKind::TrailingBuyStop => (
                &mut self.trailing_buy_stop,
                &mut self.best_trailing_buy_stop,
            ),
            BookTreeKind::TrailingSellStop => (
                &mut self.trailing_sell_stop,
                &mut self.best_trailing_sell_stop,
            ),
        }
    }

    #[inline]
    fn tree_ref(&self, kind: BookTreeKind) -> &BTreeMap<Price, u32> {
        match kind {
            BookTreeKind::Bid => &self.bids,
            BookTreeKind::Ask => &self.asks,
            BookTreeKind::BuyStop => &self.buy_stop,
            BookTreeKind::SellStop => &self.sell_stop,
            BookTreeKind::TrailingBuyStop => &self.trailing_buy_stop,
            BookTreeKind::TrailingSellStop => &self.trailing_sell_stop,
        }
    }

    /// 按匹配优先级顺序获取指定价格之后的下一个档位索引。
    pub(crate) fn next_level_idx(&self, kind: BookTreeKind, price: Price) -> Option<u32> {
        let tree = self.tree_ref(kind);
        if kind.is_descending_best() {
            tree.range(..price).next_back().map(|(_, &idx)| idx)
        } else {
            tree.range((Bound::Excluded(price), Bound::Unbounded))
                .next()
                .map(|(_, &idx)| idx)
        }
    }

    /// 查找或创建对应价位档位，返回 `(level_idx, is_new_level, is_top)`。
    fn ensure_level(&mut self, kind: BookTreeKind, price: Price) -> (u32, bool, bool) {
        let existing = self.tree_ref(kind).get(&price).copied();
        if let Some(idx) = existing {
            let is_top = self.best_idx(kind).is_some_and(|(_, best)| best == idx);
            return (idx, false, is_top);
        }

        let level_idx = self
            .level_pool
            .insert(LevelNode::new(kind.level_type(), price));
        let descending = kind.is_descending_best();
        let (tree, best) = self.tree_parts(kind);
        tree.insert(price, level_idx);

        let is_new_best = match *best {
            None => true,
            Some((best_price, _)) => {
                if descending {
                    price > best_price
                } else {
                    price < best_price
                }
            }
        };
        if is_new_best {
            *best = Some((price, level_idx));
        }
        let is_top = best.is_some_and(|(_, b)| b == level_idx);
        (level_idx, true, is_top)
    }

    /// 删除指定价位档位，返回删除前该档位是否为最优档（`was_top`）。
    fn remove_level(&mut self, kind: BookTreeKind, level_idx: u32) -> bool {
        let price = self.level_pool[level_idx].level.price;
        let descending = kind.is_descending_best();
        let (tree, best) = self.tree_parts(kind);
        let was_top = best.is_some_and(|(_, b)| b == level_idx);
        tree.remove(&price);

        if was_top {
            *best = if descending {
                tree.last_key_value().map(|(&p, &idx)| (p, idx))
            } else {
                tree.first_key_value().map(|(&p, &idx)| (p, idx))
            };
        }

        self.level_pool.remove(level_idx);
        was_top
    }

    /// 将订单链接到指定档位末尾并累加聚合数量。
    fn link_order_to_level(
        &mut self,
        level_idx: u32,
        order_idx: u32,
        order_pool: &mut Slab<OrderNode>,
    ) {
        let (leaves, hidden, visible) = {
            let o = &order_pool[order_idx].order;
            (o.leaves_quantity, o.hidden_quantity(), o.visible_quantity())
        };

        let tail = self.level_pool[level_idx].tail;
        if tail != NONE {
            order_pool[tail].next = order_idx;
            order_pool[order_idx].prev = tail;
        } else {
            self.level_pool[level_idx].head = order_idx;
            order_pool[order_idx].prev = NONE;
        }
        order_pool[order_idx].next = NONE;
        order_pool[order_idx].level_idx = level_idx;
        self.level_pool[level_idx].tail = order_idx;

        let lvl = &mut self.level_pool[level_idx].level;
        lvl.total_volume += leaves;
        lvl.hidden_volume += hidden;
        lvl.visible_volume += visible;
        lvl.orders += 1;
    }

    /// 将订单从其所在档位双向链表中摘除并扣减订单计数（不修改总量）。
    fn unlink_order_from_level(&mut self, order_idx: u32, order_pool: &mut Slab<OrderNode>) {
        let (prev, next, level_idx) = {
            let node = &mut order_pool[order_idx];
            let res = (node.prev, node.next, node.level_idx);
            node.prev = NONE;
            node.next = NONE;
            node.level_idx = NONE;
            res
        };
        if prev != NONE {
            order_pool[prev].next = next;
        } else {
            self.level_pool[level_idx].head = next;
        }
        if next != NONE {
            order_pool[next].prev = prev;
        } else {
            self.level_pool[level_idx].tail = prev;
        }
        self.level_pool[level_idx].level.orders -= 1;
    }

    /// 向指定盘口树中添加订单，返回档位变更详情。
    pub(crate) fn add_order_to(
        &mut self,
        kind: BookTreeKind,
        price: Price,
        order_idx: u32,
        order_pool: &mut Slab<OrderNode>,
    ) -> LevelUpdate {
        let (level_idx, is_new, is_top) = self.ensure_level(kind, price);
        self.link_order_to_level(level_idx, order_idx, order_pool);
        let update_type = if is_new {
            UpdateType::Add
        } else {
            UpdateType::Update
        };
        LevelUpdate::new(update_type, self.level_pool[level_idx].level, is_top)
    }

    /// 在订单减量或成交后同步更新对应档位（若 `order.leaves_quantity == 0` 则摘链）。
    pub(crate) fn reduce_order_in(
        &mut self,
        kind: BookTreeKind,
        order_idx: u32,
        quantity: Quantity,
        hidden_delta: Quantity,
        visible_delta: Quantity,
        order_pool: &mut Slab<OrderNode>,
    ) -> LevelUpdate {
        let level_idx = order_pool[order_idx].level_idx;
        let leaves_zero = order_pool[order_idx].order.leaves_quantity == 0;

        {
            let lvl = &mut self.level_pool[level_idx].level;
            lvl.total_volume -= quantity;
            lvl.hidden_volume -= hidden_delta;
            lvl.visible_volume -= visible_delta;
        }

        if leaves_zero {
            self.unlink_order_from_level(order_idx, order_pool);
        }

        let snapshot = self.level_pool[level_idx].level;
        if snapshot.total_volume == 0 {
            let was_top = self.remove_level(kind, level_idx);
            LevelUpdate::new(UpdateType::Delete, snapshot, was_top)
        } else {
            let is_top = self.best_idx(kind).is_some_and(|(_, b)| b == level_idx);
            LevelUpdate::new(UpdateType::Update, snapshot, is_top)
        }
    }

    /// 从指定盘口树中直接删除订单，返回档位变更详情。
    pub(crate) fn delete_order_from(
        &mut self,
        kind: BookTreeKind,
        order_idx: u32,
        order_pool: &mut Slab<OrderNode>,
    ) -> LevelUpdate {
        let level_idx = order_pool[order_idx].level_idx;
        let (leaves, hidden, visible) = {
            let o = &order_pool[order_idx].order;
            (o.leaves_quantity, o.hidden_quantity(), o.visible_quantity())
        };

        {
            let lvl = &mut self.level_pool[level_idx].level;
            lvl.total_volume -= leaves;
            lvl.hidden_volume -= hidden;
            lvl.visible_volume -= visible;
        }
        self.unlink_order_from_level(order_idx, order_pool);

        let snapshot = self.level_pool[level_idx].level;
        if snapshot.total_volume == 0 {
            let was_top = self.remove_level(kind, level_idx);
            LevelUpdate::new(UpdateType::Delete, snapshot, was_top)
        } else {
            let is_top = self.best_idx(kind).is_some_and(|(_, b)| b == level_idx);
            LevelUpdate::new(UpdateType::Update, snapshot, is_top)
        }
    }

    /// 遍历当前订单簿全部 6 组档位树的每个档位队头索引（严格 O(档位数)，零堆分配）。
    pub(crate) fn for_each_level_head(&self, mut f: impl FnMut(u32)) {
        for tree in [
            &self.bids,
            &self.asks,
            &self.buy_stop,
            &self.sell_stop,
            &self.trailing_buy_stop,
            &self.trailing_sell_stop,
        ] {
            for &level_idx in tree.values() {
                f(self.level_pool[level_idx].head);
            }
        }
    }

    // ---- 市场价格与止损基准价格维护 ----

    #[inline]
    pub(crate) fn market_price_bid(&self) -> Price {
        match self.best_bid {
            Some((best, _)) => {
                if self.matching_bid_price != 0 {
                    self.matching_bid_price.min(best)
                } else {
                    best
                }
            }
            None => self.matching_bid_price,
        }
    }

    #[inline]
    pub(crate) fn market_price_ask(&self) -> Price {
        match self.best_ask {
            Some((best, _)) => {
                if self.matching_ask_price != u64::MAX {
                    self.matching_ask_price.max(best)
                } else {
                    best
                }
            }
            None => self.matching_ask_price,
        }
    }

    #[inline]
    pub(crate) fn market_trailing_stop_price_bid(&self) -> Price {
        let best = self.best_bid.map_or(0, |(p, _)| p);
        self.last_bid_price.min(best)
    }

    #[inline]
    pub(crate) fn market_trailing_stop_price_ask(&self) -> Price {
        let best = self.best_ask.map_or(u64::MAX, |(p, _)| p);
        self.last_ask_price.max(best)
    }

    #[inline]
    pub(crate) fn update_last_price(&mut self, order: &Order, price: Price) {
        if order.is_buy() {
            self.last_bid_price = price;
        } else {
            self.last_ask_price = price;
        }
    }

    #[inline]
    pub(crate) fn update_matching_price(&mut self, order: &Order, price: Price) {
        if order.is_buy() {
            self.matching_bid_price = price;
        } else {
            self.matching_ask_price = price;
        }
    }

    #[inline]
    pub(crate) fn reset_matching_price(&mut self) {
        self.matching_bid_price = 0;
        self.matching_ask_price = u64::MAX;
    }

    /// 根据当前市场价重新计算追踪止损单的新触发价。
    pub(crate) fn calculate_trailing_stop_price(&self, order: &Order) -> Price {
        let market_price = if order.is_buy() {
            self.market_trailing_stop_price_ask()
        } else {
            self.market_trailing_stop_price_bid()
        };

        let (dist, step): (u64, u64) = if order.trailing_distance < 0 {
            let pct_dist = (-order.trailing_distance) as u128;
            let pct_step = (-order.trailing_step) as u128;
            let m = market_price as u128;
            (
                (pct_dist * m / 10_000).min(u64::MAX as u128) as u64,
                (pct_step * m / 10_000).min(u64::MAX as u128) as u64,
            )
        } else {
            (order.trailing_distance as u64, order.trailing_step as u64)
        };

        let old_price = order.stop_price;
        if order.is_buy() {
            let new_price = market_price.saturating_add(dist);
            if new_price < old_price && (old_price - new_price) >= step {
                return new_price;
            }
        } else {
            let new_price = market_price.saturating_sub(dist);
            if new_price > old_price && (new_price - old_price) >= step {
                return new_price;
            }
        }

        old_price
    }
}

impl fmt::Display for OrderBook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "OrderBook(symbol={}, bids={}, asks={}, buy_stop={}, sell_stop={}, trailing_buy_stop={}, trailing_sell_stop={})",
            self.symbol,
            self.bids.len(),
            self.asks.len(),
            self.buy_stop.len(),
            self.sell_stop.len(),
            self.trailing_buy_stop.len(),
            self.trailing_sell_stop.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_book_add_reduce_delete_updates_top_and_levels() {
        let mut pool = Slab::with_capacity(16);
        let mut book = OrderBook::new(Symbol::new(0, "BTCUSDT"));
        assert!(book.is_empty());

        let o1 = pool.insert(OrderNode::new(Order::buy_limit(1, 0, 100, 10)));
        let o2 = pool.insert(OrderNode::new(Order::buy_limit(2, 0, 100, 20)));
        let o3 = pool.insert(OrderNode::new(Order::buy_limit(3, 0, 105, 15)));
        let o4 = pool.insert(OrderNode::new(Order::sell_limit(4, 0, 110, 25)));

        let u1 = book.add_order_to(BookTreeKind::Bid, 100, o1, &mut pool);
        assert_eq!(u1.update_type, UpdateType::Add);
        assert!(u1.top);

        let u2 = book.add_order_to(BookTreeKind::Bid, 100, o2, &mut pool);
        assert_eq!(u2.update_type, UpdateType::Update);
        assert!(u2.top);
        assert_eq!(book.best_bid().unwrap().total_volume, 30);

        // 更高买价成为新的最优买一
        let u3 = book.add_order_to(BookTreeKind::Bid, 105, o3, &mut pool);
        assert_eq!(u3.update_type, UpdateType::Add);
        assert!(u3.top);
        assert_eq!(book.best_bid().unwrap().price, 105);

        let u4 = book.add_order_to(BookTreeKind::Ask, 110, o4, &mut pool);
        assert_eq!(u4.update_type, UpdateType::Add);
        assert!(u4.top);
        assert_eq!(book.spread(), Some(5));

        // 删掉非最优买单 o1，top 必须为 false
        let del1 = book.delete_order_from(BookTreeKind::Bid, o1, &mut pool);
        assert_eq!(del1.update_type, UpdateType::Update);
        assert!(!del1.top);

        // 删掉非最优整个价位 100（仅剩 o2），top 依然必须为 false
        let del2 = book.delete_order_from(BookTreeKind::Bid, o2, &mut pool);
        assert_eq!(del2.update_type, UpdateType::Delete);
        assert!(!del2.top);
        assert_eq!(book.best_bid().unwrap().price, 105);

        // 减量最优档位 o3 至 0，top 必须为 true，且删档位后 best_bid 变为 None
        pool[o3].order.leaves_quantity = 0;
        let red3 = book.reduce_order_in(BookTreeKind::Bid, o3, 15, 0, 15, &mut pool);
        assert_eq!(red3.update_type, UpdateType::Delete);
        assert!(red3.top);
        assert!(book.best_bid().is_none());

        let (bids, asks) = book.depth(5);
        assert!(bids.is_empty());
        assert_eq!(asks.len(), 1);
    }

    #[test]
    fn order_book_next_level_direction() {
        let mut pool = Slab::with_capacity(16);
        let mut book = OrderBook::new(Symbol::new(0, "TEST"));

        for (id, price) in [(1, 100), (2, 105), (3, 102)] {
            let idx = pool.insert(OrderNode::new(Order::buy_limit(id, 0, price, 10)));
            book.add_order_to(BookTreeKind::Bid, price, idx, &mut pool);
        }
        let bid_prices: Vec<Price> = book.bids().map(|l| l.price).collect();
        assert_eq!(bid_prices, vec![105, 102, 100]);

        let next = book.next_level_idx(BookTreeKind::Bid, 105).unwrap();
        assert_eq!(book.level_pool[next].level.price, 102);

        for (id, price) in [(4, 110), (5, 115), (6, 112)] {
            let idx = pool.insert(OrderNode::new(Order::sell_limit(id, 0, price, 10)));
            book.add_order_to(BookTreeKind::Ask, price, idx, &mut pool);
        }
        let ask_prices: Vec<Price> = book.asks().map(|l| l.price).collect();
        assert_eq!(ask_prices, vec![110, 112, 115]);

        let next_ask = book.next_level_idx(BookTreeKind::Ask, 110).unwrap();
        assert_eq!(book.level_pool[next_ask].level.price, 112);
    }

    #[test]
    fn order_book_stop_levels_and_trailing_calculation() {
        let mut pool = Slab::with_capacity(16);
        let mut book = OrderBook::new(Symbol::new(0, "TEST"));

        let b1 = pool.insert(OrderNode::new(Order::buy_limit(1, 0, 100, 10)));
        let a1 = pool.insert(OrderNode::new(Order::sell_limit(2, 0, 200, 10)));
        book.add_order_to(BookTreeKind::Bid, 100, b1, &mut pool);
        book.add_order_to(BookTreeKind::Ask, 200, a1, &mut pool);

        let bs = pool.insert(OrderNode::new(Order::buy_stop(3, 0, 220, 5)));
        let ss = pool.insert(OrderNode::new(Order::sell_stop(4, 0, 90, 5)));
        book.add_order_to(BookTreeKind::BuyStop, 220, bs, &mut pool);
        book.add_order_to(BookTreeKind::SellStop, 90, ss, &mut pool);
        assert_eq!(book.best_buy_stop().unwrap().price, 220);
        assert_eq!(book.best_sell_stop().unwrap().price, 90);

        // 触发 last_price 设置后再计算追踪止损价
        book.update_last_price(&Order::buy_limit(1, 0, 100, 10), 100);
        book.update_last_price(&Order::sell_limit(2, 0, 200, 10), 200);

        let tbs = Order::trailing_buy_stop(5, 0, 1000, 10, 10, 5);
        assert_eq!(book.calculate_trailing_stop_price(&tbs), 210);
        let tbs_idx = pool.insert(OrderNode::new(tbs));
        book.add_order_to(BookTreeKind::TrailingBuyStop, 210, tbs_idx, &mut pool);
        assert_eq!(book.best_trailing_buy_stop().unwrap().price, 210);

        let tss = Order::trailing_sell_stop_limit(6, 0, 0, 10, 10, -1000, -500);
        assert_eq!(book.calculate_trailing_stop_price(&tss), 90);
        let tss_idx = pool.insert(OrderNode::new(tss));
        book.add_order_to(BookTreeKind::TrailingSellStop, 90, tss_idx, &mut pool);
        assert_eq!(book.best_trailing_sell_stop().unwrap().price, 90);

        // 触发 market_price / matching_price 逻辑检查
        assert_eq!(book.market_price_bid(), 100);
        assert_eq!(book.market_price_ask(), 200);
        book.update_last_price(&Order::buy_market(7, 0, 1), 205);
        book.update_matching_price(&Order::buy_market(7, 0, 1), 80);
        assert_eq!(book.last_bid_price(), Some(205));
        assert_eq!(book.market_price_bid(), 80);
        book.reset_matching_price();
        assert_eq!(book.market_price_bid(), 100);
    }
}
