//! 市场与撮合引擎核心管理器（[`MarketManager`]）。
//!
//! 管理交易标的、订单簿、全局订单池与哈希索引，支持限价/市价/止损/追踪止损订单、
//! `GTC`/`IOC`/`FOK`/`AON` 有效时间策略、冰山与隐藏单、In-Flight Mitigation 改单、
//! 换单以及做市商原子双边报价（`add_quote`）。

use crate::book::{BookTreeKind, LevelNode, OrderBook, OrderNode};
use crate::error::ErrorCode;
use crate::handler::{DefaultHandler, MarketHandler};
use crate::hash::FastHashMap;
use crate::order::Order;
use crate::slab::{NONE, Slab};
use crate::types::{
    LevelUpdate, OrderId, OrderSide, OrderType, Price, Quantity, Quote, Symbol, SymbolId,
    TimeInForce, UpdateType,
};

/// 默认全局订单初始容量（2 的幂，避免初期高频扩容）。
const DEFAULT_ORDER_CAPACITY: usize = 16_384;

/// 引擎内部核心状态（与 `handler` 拆分存储，以实现零借用冲突的静态事件分发）。
struct EngineState {
    symbols: Vec<Option<Symbol>>,
    order_books: Vec<Option<OrderBook>>,
    order_pool: Slab<OrderNode>,
    orders: FastHashMap<OrderId, u32>,
    matching: bool,
}

impl EngineState {
    fn new() -> Self {
        Self {
            symbols: Vec::with_capacity(64),
            order_books: Vec::with_capacity(64),
            order_pool: Slab::with_capacity(DEFAULT_ORDER_CAPACITY),
            orders: FastHashMap::with_capacity_and_hasher(
                DEFAULT_ORDER_CAPACITY,
                Default::default(),
            ),
            matching: false,
        }
    }
}

/// 撮合引擎主管理器。
///
/// 通过泛型参数 `H: MarketHandler` 在编译期单态化绑定事件回调处理器：
/// - 若只需查询订单簿结果、不关心回调事件，可直接调用 [`MarketManager::new()`]，使用零开销 [`DefaultHandler`]。
/// - 若需要接收成交、挂单、撤单、档位增量更新或失败通知，可调用 [`MarketManager::with_handler`]。
///
/// 默认情况下自动撮合为关闭状态（`false`），便于先导入历史盘口再调用 [`enable_matching`](Self::enable_matching) 统一撮合；
/// 也可链式调用 [`.with_matching(true)`](Self::with_matching) 立即开启自动撮合。
///
/// # 示例
/// ```
/// use matchcore::{MarketManager, Order, Symbol};
///
/// let mut engine = MarketManager::new().with_matching(true);
/// let sym = Symbol::new(0, "BTCUSDT");
/// engine.add_symbol(sym).unwrap();
/// engine.add_order_book(sym).unwrap();
///
/// engine.add_order(Order::sell_limit(1, 0, 50_000, 10)).unwrap();
/// engine.add_order(Order::buy_limit(2, 0, 50_000, 4)).unwrap();
///
/// let book = engine.order_book(0).unwrap();
/// assert_eq!(book.best_ask().unwrap().total_volume, 6);
/// ```
pub struct MarketManager<H: MarketHandler = DefaultHandler> {
    handler: H,
    state: EngineState,
}

impl Default for MarketManager<DefaultHandler> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl MarketManager<DefaultHandler> {
    /// 创建使用零开销 [`DefaultHandler`] 的撮合引擎实例（默认关闭自动撮合）。
    #[must_use]
    pub fn new() -> Self {
        Self::with_handler(DefaultHandler)
    }
}

impl<H: MarketHandler> MarketManager<H> {
    /// 使用自定义 [`MarketHandler`] 创建撮合引擎实例（默认关闭自动撮合）。
    #[must_use]
    pub fn with_handler(handler: H) -> Self {
        Self {
            handler,
            state: EngineState::new(),
        }
    }

    /// 链式配置是否在初始化后立即开启自动撮合。
    #[must_use]
    pub fn with_matching(mut self, enabled: bool) -> Self {
        if enabled {
            self.enable_matching();
        } else {
            self.disable_matching();
        }
        self
    }

    /// 获取事件处理器的只读引用。
    #[inline]
    #[must_use]
    pub const fn handler(&self) -> &H {
        &self.handler
    }

    /// 获取事件处理器的可变引用。
    #[inline]
    pub const fn handler_mut(&mut self) -> &mut H {
        &mut self.handler
    }

    // ---- 只读查询接口 ----

    /// 按标的编号查询标的信息。
    #[inline]
    #[must_use]
    pub fn symbol(&self, id: SymbolId) -> Option<&Symbol> {
        self.state.symbols.get(id as usize).and_then(|s| s.as_ref())
    }

    /// 按标的编号查询对应的订单簿。
    #[inline]
    #[must_use]
    pub fn order_book(&self, id: SymbolId) -> Option<&OrderBook> {
        self.state
            .order_books
            .get(id as usize)
            .and_then(|b| b.as_ref())
    }

    /// 按订单编号查询仍在簿（含止损簿）中的活跃订单。
    #[inline]
    #[must_use]
    pub fn order(&self, id: OrderId) -> Option<&Order> {
        if id == 0 {
            return None;
        }
        self.state
            .orders
            .get(&id)
            .map(|&idx| &self.state.order_pool[idx].order)
    }

    /// 获取当前引擎内所有活跃挂单（含限价与止损）的总笔数。
    #[inline]
    #[must_use]
    pub fn orders_count(&self) -> usize {
        self.state.orders.len()
    }

    /// 是否已开启自动撮合。
    #[inline]
    #[must_use]
    pub const fn is_matching_enabled(&self) -> bool {
        self.state.matching
    }

    // ---- 撮合控制接口 ----

    /// 开启自动撮合，并立即对所有订单簿执行一轮交叉盘口撮合。
    pub fn enable_matching(&mut self) {
        self.state.matching = true;
        self.match_all();
    }

    /// 关闭自动撮合（后续挂单仅入簿不立即撮合，可由 [`match_all`](Self::match_all) 手动触发）。
    #[inline]
    pub fn disable_matching(&mut self) {
        self.state.matching = false;
    }

    /// 手动撮合所有订单簿中的交叉盘口订单。
    pub fn match_all(&mut self) {
        for sym_idx in 0..self.state.order_books.len() {
            if self.state.order_books[sym_idx].is_some() {
                match_book(&mut self.handler, &mut self.state, sym_idx);
                if let Some(book) = self.state.order_books[sym_idx].as_mut() {
                    book.reset_matching_price();
                }
            }
        }
    }

    // ---- 标的与订单簿管理接口 ----

    /// 注册新的交易标的。
    ///
    /// # Errors
    /// 当相同 `symbol.id` 已存在时返回 [`ErrorCode::SymbolDuplicate`]。
    pub fn add_symbol(&mut self, symbol: Symbol) -> Result<(), ErrorCode> {
        let idx = symbol.id as usize;
        if self.state.symbols.len() <= idx {
            self.state.symbols.resize(idx + 1, None);
        }
        if self.state.symbols[idx].is_some() {
            return Err(ErrorCode::SymbolDuplicate);
        }
        self.state.symbols[idx] = Some(symbol);
        self.handler.on_add_symbol(&symbol);
        Ok(())
    }

    /// 删除指定交易标的。
    ///
    /// # Errors
    /// 当标的未注册时返回 [`ErrorCode::SymbolNotFound`]。
    pub fn delete_symbol(&mut self, id: SymbolId) -> Result<(), ErrorCode> {
        let idx = id as usize;
        let symbol = match self.state.symbols.get_mut(idx) {
            Some(slot @ Some(_)) => slot.take().unwrap(),
            _ => return Err(ErrorCode::SymbolNotFound),
        };
        self.handler.on_delete_symbol(&symbol);
        Ok(())
    }

    /// 为已注册的标的创建订单簿。
    ///
    /// # Errors
    /// - 当标的未注册时返回 [`ErrorCode::SymbolNotFound`]。
    /// - 当该标的订单簿已存在时返回 [`ErrorCode::OrderBookDuplicate`]。
    pub fn add_order_book(&mut self, symbol: Symbol) -> Result<(), ErrorCode> {
        let idx = symbol.id as usize;
        let registered = match self.state.symbols.get(idx).and_then(|s| s.as_ref()) {
            Some(s) => *s,
            None => return Err(ErrorCode::SymbolNotFound),
        };
        if self.state.order_books.len() <= idx {
            self.state.order_books.resize_with(idx + 1, || None);
        }
        if self.state.order_books[idx].is_some() {
            return Err(ErrorCode::OrderBookDuplicate);
        }
        let book = OrderBook::new(registered);
        self.state.order_books[idx] = Some(book);
        if let Some(book_ref) = self.state.order_books[idx].as_ref() {
            self.handler.on_add_order_book(book_ref);
        }
        Ok(())
    }

    /// 删除指定标的的订单簿，并清理其中残留挂单索引避免悬挂引用。
    ///
    /// # Errors
    /// 当对应订单簿不存在时返回 [`ErrorCode::OrderBookNotFound`]。
    pub fn delete_order_book(&mut self, id: SymbolId) -> Result<(), ErrorCode> {
        let idx = id as usize;
        let book = match self.state.order_books.get_mut(idx) {
            Some(slot @ Some(_)) => slot.take().unwrap(),
            _ => return Err(ErrorCode::OrderBookNotFound),
        };
        self.handler.on_delete_order_book(&book);

        // 释放仍属于该订单簿的所有订单节点（从 level_pool 枚举或按 symbol_id 清理）
        let mut stale_ids = Vec::new();
        for (&order_id, &order_idx) in &self.state.orders {
            if self.state.order_pool[order_idx].order.symbol_id == id {
                stale_ids.push((order_id, order_idx));
            }
        }
        for (order_id, order_idx) in stale_ids {
            self.state.orders.remove(&order_id);
            self.state.order_pool.remove(order_idx);
        }
        Ok(())
    }

    // ---- 订单与报价操作接口 ----

    /// 提交新订单到撮合引擎。
    ///
    /// 失败时先触发 [`MarketHandler::on_add_order_failed`] 回调，再返回对应 `Err(ErrorCode)`。
    ///
    /// # Errors
    /// 当参数校验失败、订单簿不存在或订单编号已存在时返回对应 [`ErrorCode`]。
    pub fn add_order(&mut self, order: Order) -> Result<(), ErrorCode> {
        if let Err(err) = order.validate() {
            self.handler.on_add_order_failed(&order, err);
            return Err(err);
        }

        let sym_idx = order.symbol_id as usize;
        if !book_exists(&self.state, sym_idx) {
            self.handler
                .on_add_order_failed(&order, ErrorCode::OrderBookNotFound);
            return Err(ErrorCode::OrderBookNotFound);
        }

        if self.state.orders.contains_key(&order.id) {
            self.handler
                .on_add_order_failed(&order, ErrorCode::OrderDuplicate);
            return Err(ErrorCode::OrderDuplicate);
        }

        match order.order_type {
            OrderType::Market => add_market_order(&mut self.handler, &mut self.state, order, false),
            OrderType::Limit => {
                add_limit_order(&mut self.handler, &mut self.state, order, true, true);
            }
            OrderType::Stop | OrderType::TrailingStop => {
                add_stop_order(&mut self.handler, &mut self.state, order, false);
            }
            OrderType::StopLimit | OrderType::TrailingStopLimit => {
                add_stop_limit_order(&mut self.handler, &mut self.state, order, false);
            }
        }
        Ok(())
    }

    /// 按数量缩减活跃订单的剩余委托量（若缩减后剩余量为 0 则撤单）。
    ///
    /// # Errors
    /// 当 ID 无效、数量为 0、订单不存在或订单簿不存在时返回对应 [`ErrorCode`] 并触发失败回调。
    pub fn reduce_order(&mut self, id: OrderId, quantity: Quantity) -> Result<(), ErrorCode> {
        let res = reduce_order_internal(&mut self.handler, &mut self.state, id, quantity, false);
        if let Err(err) = res {
            self.handler.on_reduce_order_failed(id, quantity, err);
        }
        res
    }

    /// 修改活跃订单的价格与委托量（改单会失去原有价格时间优先顺序，重新挂入目标档位队尾）。
    ///
    /// # Errors
    /// 当参数非法、订单不存在或订单簿不存在时返回对应 [`ErrorCode`] 并触发失败回调。
    pub fn modify_order(
        &mut self,
        id: OrderId,
        new_price: Price,
        new_quantity: Quantity,
    ) -> Result<(), ErrorCode> {
        let res = modify_order_internal(
            &mut self.handler,
            &mut self.state,
            id,
            new_price,
            new_quantity,
            false,
            false,
        );
        if let Err(err) = res {
            self.handler
                .on_modify_order_failed(id, new_price, new_quantity, err);
        }
        res
    }

    /// 使用 In-Flight Mitigation（IFM）方式修改订单价格与目标总量。
    ///
    /// 若 `new_quantity > order.executed_quantity`，新剩余量为 `new_quantity - executed_quantity`；
    /// 否则视为目标总量已被在途成交满足，剩余委托直接撤销，避免超额成交风险。
    ///
    /// # Errors
    /// 当参数非法、订单不存在或订单簿不存在时返回对应 [`ErrorCode`] 并触发失败回调。
    pub fn mitigate_order(
        &mut self,
        id: OrderId,
        new_price: Price,
        new_quantity: Quantity,
    ) -> Result<(), ErrorCode> {
        let res = modify_order_internal(
            &mut self.handler,
            &mut self.state,
            id,
            new_price,
            new_quantity,
            true,
            false,
        );
        if let Err(err) = res {
            self.handler
                .on_modify_order_failed(id, new_price, new_quantity, err);
        }
        res
    }

    /// 撤旧换新：以新编号、新价格与新数量替换原有活跃限价单。
    ///
    /// 仅支持限价单（`OrderType::Limit`）。在删除旧单前会预先校验 `new_id` 是否与现存其他订单冲突，
    /// 确保替换操作原子安全。
    ///
    /// # Errors
    /// 当参数非法、订单不存在、订单非限价单、`new_id` 冲突或订单簿不存在时返回对应 [`ErrorCode`]。
    pub fn replace_order(
        &mut self,
        id: OrderId,
        new_id: OrderId,
        new_price: Price,
        new_quantity: Quantity,
    ) -> Result<(), ErrorCode> {
        let res = replace_order_internal(
            &mut self.handler,
            &mut self.state,
            id,
            new_id,
            new_price,
            new_quantity,
            false,
        );
        if let Err(err) = res {
            self.handler
                .on_replace_order_failed(id, new_id, new_price, new_quantity, err);
        }
        res
    }

    /// 撤销指定活跃订单。
    ///
    /// # Errors
    /// 当订单 ID 为 0、订单不存在或订单簿不存在时返回对应 [`ErrorCode`] 并触发失败回调。
    pub fn delete_order(&mut self, id: OrderId) -> Result<(), ErrorCode> {
        let res = delete_order_internal(&mut self.handler, &mut self.state, id, false);
        if let Err(err) = res {
            self.handler.on_delete_order_failed(id, err);
        }
        res
    }

    /// 按订单自身价格强制成交指定数量（常用于外部成交回报回放）。
    ///
    /// # Errors
    /// 当订单 ID 非法、数量为 0、订单不存在或订单簿不存在时返回对应 [`ErrorCode`]。
    pub fn execute_order(&mut self, id: OrderId, quantity: Quantity) -> Result<(), ErrorCode> {
        execute_order_internal(&mut self.handler, &mut self.state, id, None, quantity)
    }

    /// 按指定价格强制成交活跃订单的指定数量（常用于带成交价的外部回报回放）。
    ///
    /// # Errors
    /// 当订单 ID 非法、数量为 0、订单不存在或订单簿不存在时返回对应 [`ErrorCode`]。
    pub fn execute_order_at(
        &mut self,
        id: OrderId,
        price: Price,
        quantity: Quantity,
    ) -> Result<(), ErrorCode> {
        execute_order_internal(
            &mut self.handler,
            &mut self.state,
            id,
            Some(price),
            quantity,
        )
    }

    /// 提交做市商双边报价（原子前置校验，拆分为买卖两笔限价单并分别触发 `on_add_order`）。
    ///
    /// 前置校验包含：
    /// 1. 买单与卖单基础参数合法；
    /// 2. 目标订单簿存在；
    /// 3. `bid_order_id != ask_order_id`（防止双腿共用同一订单编号）；
    /// 4. `bid_price < ask_price`（防止双边报价自身交叉导致自成交）；
    /// 5. 买卖两笔订单 ID 均未被占用。
    ///
    /// 任一校验失败均先触发 [`MarketHandler::on_add_quote_failed`] 并整笔拒绝，保证盘口零污染。
    ///
    /// # Errors
    /// 校验不通过时返回对应 [`ErrorCode`]。
    pub fn add_quote(&mut self, quote: Quote) -> Result<(), ErrorCode> {
        let bid_order = quote.bid_order();
        let ask_order = quote.ask_order();

        if let Err(err) = bid_order.validate() {
            self.handler.on_add_quote_failed(&quote, err);
            return Err(err);
        }
        if let Err(err) = ask_order.validate() {
            self.handler.on_add_quote_failed(&quote, err);
            return Err(err);
        }

        let sym_idx = quote.symbol_id as usize;
        if !book_exists(&self.state, sym_idx) {
            self.handler
                .on_add_quote_failed(&quote, ErrorCode::OrderBookNotFound);
            return Err(ErrorCode::OrderBookNotFound);
        }

        if bid_order.id == ask_order.id {
            self.handler
                .on_add_quote_failed(&quote, ErrorCode::OrderIdInvalid);
            return Err(ErrorCode::OrderIdInvalid);
        }

        if bid_order.price >= ask_order.price {
            self.handler
                .on_add_quote_failed(&quote, ErrorCode::OrderParameterInvalid);
            return Err(ErrorCode::OrderParameterInvalid);
        }

        if self.state.orders.contains_key(&bid_order.id)
            || self.state.orders.contains_key(&ask_order.id)
        {
            self.handler
                .on_add_quote_failed(&quote, ErrorCode::OrderDuplicate);
            return Err(ErrorCode::OrderDuplicate);
        }

        self.handler.on_add_quote(&quote);
        // 双腿各自触发 on_add_order 与立即撮合，延后统一执行盘口收尾撮合与重置撮合价
        add_limit_order(&mut self.handler, &mut self.state, bid_order, true, false);
        add_limit_order(&mut self.handler, &mut self.state, ask_order, true, false);

        if self.state.matching {
            match_book(&mut self.handler, &mut self.state, sym_idx);
        }
        if let Some(book) = self.state.order_books[sym_idx].as_mut() {
            book.reset_matching_price();
        }
        Ok(())
    }
}

// ============================================================================
// 内部撮合与盘口操作实现
// ============================================================================

#[inline]
fn book_exists(state: &EngineState, sym_idx: usize) -> bool {
    state.order_books.get(sym_idx).is_some_and(Option::is_some)
}

#[inline]
fn tree_kind_for_resting(order: &Order) -> Option<BookTreeKind> {
    match (order.order_type, order.side) {
        (OrderType::Limit, OrderSide::Buy) => Some(BookTreeKind::Bid),
        (OrderType::Limit, OrderSide::Sell) => Some(BookTreeKind::Ask),
        (OrderType::Stop | OrderType::StopLimit, OrderSide::Buy) => Some(BookTreeKind::BuyStop),
        (OrderType::Stop | OrderType::StopLimit, OrderSide::Sell) => Some(BookTreeKind::SellStop),
        (OrderType::TrailingStop | OrderType::TrailingStopLimit, OrderSide::Buy) => {
            Some(BookTreeKind::TrailingBuyStop)
        }
        (OrderType::TrailingStop | OrderType::TrailingStopLimit, OrderSide::Sell) => {
            Some(BookTreeKind::TrailingSellStop)
        }
        (OrderType::Market, _) => None,
    }
}

#[inline]
fn notify_level_update<H: MarketHandler>(handler: &mut H, book: &OrderBook, update: &LevelUpdate) {
    match update.update_type {
        UpdateType::Add => handler.on_add_level(book, &update.level, update.top),
        UpdateType::Update => handler.on_update_level(book, &update.level, update.top),
        UpdateType::Delete => handler.on_delete_level(book, &update.level, update.top),
        UpdateType::None => {}
    }
    handler.on_update_order_book(book, update.top);
}

fn add_resting_order_to_book<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    order_idx: u32,
) {
    let order = state.order_pool[order_idx].order;
    let kind = tree_kind_for_resting(&order).expect("非市价挂单必有对应盘口树");
    let price = match kind {
        BookTreeKind::Bid | BookTreeKind::Ask => order.price,
        _ => order.stop_price,
    };

    let book = state.order_books[sym_idx].as_mut().unwrap();
    let update = book.add_order_to(kind, price, order_idx, &mut state.order_pool);
    if matches!(kind, BookTreeKind::Bid | BookTreeKind::Ask) {
        notify_level_update(handler, book, &update);
    }
}

fn remove_resting_order_from_book<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    order_idx: u32,
) {
    let order = state.order_pool[order_idx].order;
    let kind = tree_kind_for_resting(&order).expect("挂单必有对应盘口树");
    let book = state.order_books[sym_idx].as_mut().unwrap();
    let update = book.delete_order_from(kind, order_idx, &mut state.order_pool);
    if matches!(kind, BookTreeKind::Bid | BookTreeKind::Ask) {
        notify_level_update(handler, book, &update);
    }
}

fn reduce_resting_order_in_book<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    order_idx: u32,
    qty: Quantity,
    hidden_delta: Quantity,
    visible_delta: Quantity,
) {
    let order = state.order_pool[order_idx].order;
    let kind = tree_kind_for_resting(&order).expect("挂单必有对应盘口树");
    let book = state.order_books[sym_idx].as_mut().unwrap();
    let update = book.reduce_order_in(
        kind,
        order_idx,
        qty,
        hidden_delta,
        visible_delta,
        &mut state.order_pool,
    );
    if matches!(kind, BookTreeKind::Bid | BookTreeKind::Ask) {
        notify_level_update(handler, book, &update);
    }
}

fn add_market_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    mut order: Order,
    recursive: bool,
) {
    let sym_idx = order.symbol_id as usize;
    handler.on_add_order(&order);

    if state.matching && !recursive {
        match_market(handler, state, sym_idx, &mut order);
    }

    handler.on_delete_order(&order);

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }

    if let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
}

fn add_limit_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    mut order: Order,
    match_immediately: bool,
    run_book_match: bool,
) {
    let sym_idx = order.symbol_id as usize;
    handler.on_add_order(&order);

    if state.matching && match_immediately {
        match_limit(handler, state, sym_idx, &mut order);
    }

    if order.leaves_quantity > 0 && !order.is_ioc() && !order.is_fok() {
        let order_idx = state.order_pool.insert(OrderNode::new(order));
        state.orders.insert(order.id, order_idx);
        add_resting_order_to_book(handler, state, sym_idx, order_idx);
    } else {
        handler.on_delete_order(&order);
    }

    if state.matching && run_book_match {
        match_book(handler, state, sym_idx);
    }

    if run_book_match && let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
}

fn add_stop_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    mut order: Order,
    recursive: bool,
) {
    let sym_idx = order.symbol_id as usize;
    if order.is_trailing_stop() || order.is_trailing_stop_limit() {
        let book = state.order_books[sym_idx].as_ref().unwrap();
        order.stop_price = book.calculate_trailing_stop_price(&order);
    }

    handler.on_add_order(&order);

    if state.matching && !recursive {
        let arbitrage = {
            let book = state.order_books[sym_idx].as_ref().unwrap();
            let stop_price = if order.is_buy() {
                book.market_price_ask()
            } else {
                book.market_price_bid()
            };
            if order.is_buy() {
                order.stop_price <= stop_price
            } else {
                order.stop_price >= stop_price
            }
        };

        if arbitrage {
            order.order_type = OrderType::Market;
            order.price = 0;
            order.stop_price = 0;
            order.time_in_force = if order.is_fok() {
                TimeInForce::Fok
            } else {
                TimeInForce::Ioc
            };
            handler.on_update_order(&order);
            match_market(handler, state, sym_idx, &mut order);
            handler.on_delete_order(&order);
            if state.matching {
                match_book(handler, state, sym_idx);
            }
            if let Some(book) = state.order_books[sym_idx].as_mut() {
                book.reset_matching_price();
            }
            return;
        }
    }

    if order.leaves_quantity > 0 {
        let order_idx = state.order_pool.insert(OrderNode::new(order));
        state.orders.insert(order.id, order_idx);
        add_resting_order_to_book(handler, state, sym_idx, order_idx);
    } else {
        handler.on_delete_order(&order);
    }

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }
    if let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
}

fn add_stop_limit_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    mut order: Order,
    recursive: bool,
) {
    let sym_idx = order.symbol_id as usize;
    if order.is_trailing_stop() || order.is_trailing_stop_limit() {
        let diff = (order.price as i128) - (order.stop_price as i128);
        let book = state.order_books[sym_idx].as_ref().unwrap();
        order.stop_price = book.calculate_trailing_stop_price(&order);
        order.price = (order.stop_price as i128 + diff).clamp(0, u64::MAX as i128) as u64;
    }

    handler.on_add_order(&order);

    if state.matching && !recursive {
        let arbitrage = {
            let book = state.order_books[sym_idx].as_ref().unwrap();
            let stop_price = if order.is_buy() {
                book.market_price_ask()
            } else {
                book.market_price_bid()
            };
            if order.is_buy() {
                order.stop_price <= stop_price
            } else {
                order.stop_price >= stop_price
            }
        };

        if arbitrage {
            order.order_type = OrderType::Limit;
            order.stop_price = 0;
            handler.on_update_order(&order);
            match_limit(handler, state, sym_idx, &mut order);

            if order.leaves_quantity > 0 && !order.is_ioc() && !order.is_fok() {
                let order_idx = state.order_pool.insert(OrderNode::new(order));
                state.orders.insert(order.id, order_idx);
                add_resting_order_to_book(handler, state, sym_idx, order_idx);
            } else {
                handler.on_delete_order(&order);
            }

            if state.matching {
                match_book(handler, state, sym_idx);
            }
            if let Some(book) = state.order_books[sym_idx].as_mut() {
                book.reset_matching_price();
            }
            return;
        }
    }

    if order.leaves_quantity > 0 {
        let order_idx = state.order_pool.insert(OrderNode::new(order));
        state.orders.insert(order.id, order_idx);
        add_resting_order_to_book(handler, state, sym_idx, order_idx);
    } else {
        handler.on_delete_order(&order);
    }

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }
    if let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
}

fn reduce_order_internal<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    id: OrderId,
    quantity: Quantity,
    recursive: bool,
) -> Result<(), ErrorCode> {
    if id == 0 {
        return Err(ErrorCode::OrderIdInvalid);
    }
    if quantity == 0 {
        return Err(ErrorCode::OrderQuantityInvalid);
    }

    let Some(&order_idx) = state.orders.get(&id) else {
        return Err(ErrorCode::OrderNotFound);
    };
    let sym_idx = state.order_pool[order_idx].order.symbol_id as usize;
    if !book_exists(state, sym_idx) {
        return Err(ErrorCode::OrderBookNotFound);
    }

    let (actual_qty, hidden_delta, visible_delta, order_snapshot) = {
        let o = &mut state.order_pool[order_idx].order;
        let actual = quantity.min(o.leaves_quantity);
        let hidden_before = o.hidden_quantity();
        let visible_before = o.visible_quantity();
        o.leaves_quantity -= actual;
        let hd = hidden_before - o.hidden_quantity();
        let vd = visible_before - o.visible_quantity();
        (actual, hd, vd, *o)
    };

    if order_snapshot.leaves_quantity > 0 {
        handler.on_update_order(&order_snapshot);
        reduce_resting_order_in_book(
            handler,
            state,
            sym_idx,
            order_idx,
            actual_qty,
            hidden_delta,
            visible_delta,
        );
    } else {
        handler.on_delete_order(&order_snapshot);
        reduce_resting_order_in_book(
            handler,
            state,
            sym_idx,
            order_idx,
            actual_qty,
            hidden_delta,
            visible_delta,
        );
        state.orders.remove(&id);
        state.order_pool.remove(order_idx);
    }

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }
    if !recursive && let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
    Ok(())
}

fn modify_order_internal<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    id: OrderId,
    new_price: Price,
    new_quantity: Quantity,
    mitigate: bool,
    recursive: bool,
) -> Result<(), ErrorCode> {
    if id == 0 {
        return Err(ErrorCode::OrderIdInvalid);
    }
    if new_quantity == 0 {
        return Err(ErrorCode::OrderQuantityInvalid);
    }

    let Some(&order_idx) = state.orders.get(&id) else {
        return Err(ErrorCode::OrderNotFound);
    };
    let sym_idx = state.order_pool[order_idx].order.symbol_id as usize;
    if !book_exists(state, sym_idx) {
        return Err(ErrorCode::OrderBookNotFound);
    }

    remove_resting_order_from_book(handler, state, sym_idx, order_idx);

    let mut order_copy = {
        let o = &mut state.order_pool[order_idx].order;
        o.price = new_price;
        o.quantity = new_quantity;
        o.leaves_quantity = if mitigate {
            new_quantity.saturating_sub(o.executed_quantity)
        } else {
            new_quantity
        };
        *o
    };

    if order_copy.leaves_quantity > 0 {
        handler.on_update_order(&order_copy);

        if state.matching && !recursive && order_copy.is_limit() {
            match_limit(handler, state, sym_idx, &mut order_copy);
            state.order_pool[order_idx].order = order_copy;
        }

        if order_copy.leaves_quantity > 0 {
            add_resting_order_to_book(handler, state, sym_idx, order_idx);
        }
    }

    if order_copy.leaves_quantity == 0 {
        handler.on_delete_order(&order_copy);
        state.orders.remove(&id);
        state.order_pool.remove(order_idx);
    }

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }
    if !recursive && let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
    Ok(())
}

fn replace_order_internal<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    id: OrderId,
    new_id: OrderId,
    new_price: Price,
    new_quantity: Quantity,
    recursive: bool,
) -> Result<(), ErrorCode> {
    if id == 0 || new_id == 0 {
        return Err(ErrorCode::OrderIdInvalid);
    }
    if new_quantity == 0 {
        return Err(ErrorCode::OrderQuantityInvalid);
    }

    let Some(&order_idx) = state.orders.get(&id) else {
        return Err(ErrorCode::OrderNotFound);
    };
    let old_order = state.order_pool[order_idx].order;
    if !old_order.is_limit() {
        return Err(ErrorCode::OrderTypeInvalid);
    }
    let sym_idx = old_order.symbol_id as usize;
    if !book_exists(state, sym_idx) {
        return Err(ErrorCode::OrderBookNotFound);
    }
    if new_id != id && state.orders.contains_key(&new_id) {
        return Err(ErrorCode::OrderDuplicate);
    }

    remove_resting_order_from_book(handler, state, sym_idx, order_idx);
    handler.on_delete_order(&old_order);
    state.orders.remove(&id);

    let mut new_order = {
        let o = &mut state.order_pool[order_idx].order;
        o.id = new_id;
        o.price = new_price;
        o.quantity = new_quantity;
        o.executed_quantity = 0;
        o.leaves_quantity = new_quantity;
        *o
    };

    handler.on_add_order(&new_order);

    if state.matching && !recursive {
        match_limit(handler, state, sym_idx, &mut new_order);
        state.order_pool[order_idx].order = new_order;
    }

    if new_order.leaves_quantity > 0 {
        state.orders.insert(new_order.id, order_idx);
        add_resting_order_to_book(handler, state, sym_idx, order_idx);
    } else {
        handler.on_delete_order(&new_order);
        state.order_pool.remove(order_idx);
    }

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }
    if !recursive && let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
    Ok(())
}

fn delete_order_internal<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    id: OrderId,
    recursive: bool,
) -> Result<(), ErrorCode> {
    if id == 0 {
        return Err(ErrorCode::OrderIdInvalid);
    }

    let Some(&order_idx) = state.orders.get(&id) else {
        return Err(ErrorCode::OrderNotFound);
    };
    let order_snapshot = state.order_pool[order_idx].order;
    let sym_idx = order_snapshot.symbol_id as usize;
    if !book_exists(state, sym_idx) {
        return Err(ErrorCode::OrderBookNotFound);
    }

    remove_resting_order_from_book(handler, state, sym_idx, order_idx);
    handler.on_delete_order(&order_snapshot);
    state.orders.remove(&id);
    state.order_pool.remove(order_idx);

    if state.matching && !recursive {
        match_book(handler, state, sym_idx);
    }
    if !recursive && let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
    Ok(())
}

fn execute_order_internal<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    id: OrderId,
    explicit_price: Option<Price>,
    quantity: Quantity,
) -> Result<(), ErrorCode> {
    if id == 0 {
        return Err(ErrorCode::OrderIdInvalid);
    }
    if quantity == 0 {
        return Err(ErrorCode::OrderQuantityInvalid);
    }

    let Some(&order_idx) = state.orders.get(&id) else {
        return Err(ErrorCode::OrderNotFound);
    };
    let initial_order = state.order_pool[order_idx].order;
    let sym_idx = initial_order.symbol_id as usize;
    if !book_exists(state, sym_idx) {
        return Err(ErrorCode::OrderBookNotFound);
    }

    let actual_qty = quantity.min(initial_order.leaves_quantity);
    let exec_price = explicit_price.unwrap_or(initial_order.price);

    handler.on_execute_order(&initial_order, exec_price, actual_qty);
    {
        let book = state.order_books[sym_idx].as_mut().unwrap();
        book.update_last_price(&initial_order, exec_price);
        book.update_matching_price(&initial_order, exec_price);
    }

    let (hidden_delta, visible_delta, updated_order) = {
        let o = &mut state.order_pool[order_idx].order;
        let hidden_before = o.hidden_quantity();
        let visible_before = o.visible_quantity();
        o.executed_quantity += actual_qty;
        o.leaves_quantity -= actual_qty;
        let hd = hidden_before - o.hidden_quantity();
        let vd = visible_before - o.visible_quantity();
        (hd, vd, *o)
    };

    reduce_resting_order_in_book(
        handler,
        state,
        sym_idx,
        order_idx,
        actual_qty,
        hidden_delta,
        visible_delta,
    );

    if updated_order.leaves_quantity > 0 {
        handler.on_update_order(&updated_order);
    } else {
        handler.on_delete_order(&updated_order);
        state.orders.remove(&id);
        state.order_pool.remove(order_idx);
    }

    if state.matching {
        match_book(handler, state, sym_idx);
    }
    if let Some(book) = state.order_books[sym_idx].as_mut() {
        book.reset_matching_price();
    }
    Ok(())
}

// ============================================================================
// 撮合核心逻辑
// ============================================================================

fn match_book<H: MarketHandler>(handler: &mut H, state: &mut EngineState, sym_idx: usize) {
    loop {
        loop {
            let (bid_price, bid_lvl_idx, ask_price, ask_lvl_idx) = {
                let book = state.order_books[sym_idx].as_ref().unwrap();
                match (
                    book.best_idx(BookTreeKind::Bid),
                    book.best_idx(BookTreeKind::Ask),
                ) {
                    (Some((bp, bl)), Some((ap, al))) if bp >= ap => (bp, bl, ap, al),
                    _ => break,
                }
            };
            let _ = (bid_price, ask_price);

            let (mut bid_ord_idx, mut ask_ord_idx) = {
                let book = state.order_books[sym_idx].as_ref().unwrap();
                (
                    book.level_pool[bid_lvl_idx].head,
                    book.level_pool[ask_lvl_idx].head,
                )
            };

            while bid_ord_idx != NONE && ask_ord_idx != NONE {
                let (next_bid, next_ask, bid_aon, ask_aon) = {
                    let b = &state.order_pool[bid_ord_idx];
                    let a = &state.order_pool[ask_ord_idx];
                    (b.next, a.next, b.order.is_aon(), a.order.is_aon())
                };

                if bid_aon || ask_aon {
                    let chain = {
                        let book = state.order_books[sym_idx].as_ref().unwrap();
                        calculate_matching_chain_crossed(
                            book,
                            &state.order_pool,
                            bid_lvl_idx,
                            ask_lvl_idx,
                        )
                    };
                    if chain == 0 {
                        return;
                    }

                    if bid_aon {
                        let price = state.order_pool[bid_ord_idx].order.price;
                        execute_matching_chain(
                            handler,
                            state,
                            sym_idx,
                            BookTreeKind::Bid,
                            bid_lvl_idx,
                            price,
                            chain,
                        );
                        execute_matching_chain(
                            handler,
                            state,
                            sym_idx,
                            BookTreeKind::Ask,
                            ask_lvl_idx,
                            price,
                            chain,
                        );
                    } else {
                        let price = state.order_pool[ask_ord_idx].order.price;
                        execute_matching_chain(
                            handler,
                            state,
                            sym_idx,
                            BookTreeKind::Ask,
                            ask_lvl_idx,
                            price,
                            chain,
                        );
                        execute_matching_chain(
                            handler,
                            state,
                            sym_idx,
                            BookTreeKind::Bid,
                            bid_lvl_idx,
                            price,
                            chain,
                        );
                    }
                    break;
                }

                let bid_leaves = state.order_pool[bid_ord_idx].order.leaves_quantity;
                let ask_leaves = state.order_pool[ask_ord_idx].order.leaves_quantity;
                let (exec_idx, reduce_idx) = if bid_leaves <= ask_leaves {
                    (bid_ord_idx, ask_ord_idx)
                } else {
                    (ask_ord_idx, bid_ord_idx)
                };

                let exec_order = state.order_pool[exec_idx].order;
                let qty = exec_order.leaves_quantity;
                let price = exec_order.price;

                handler.on_execute_order(&exec_order, price, qty);
                {
                    let book = state.order_books[sym_idx].as_mut().unwrap();
                    book.update_last_price(&exec_order, price);
                    book.update_matching_price(&exec_order, price);
                }
                state.order_pool[exec_idx].order.executed_quantity += qty;
                let _ = delete_order_internal(handler, state, exec_order.id, true);

                let reduce_order = state.order_pool[reduce_idx].order;
                handler.on_execute_order(&reduce_order, price, qty);
                {
                    let book = state.order_books[sym_idx].as_mut().unwrap();
                    book.update_last_price(&reduce_order, price);
                    book.update_matching_price(&reduce_order, price);
                }
                state.order_pool[reduce_idx].order.executed_quantity += qty;
                let _ = reduce_order_internal(handler, state, reduce_order.id, qty, true);

                match bid_leaves.cmp(&ask_leaves) {
                    std::cmp::Ordering::Less => {
                        bid_ord_idx = next_bid;
                    }
                    std::cmp::Ordering::Greater => {
                        ask_ord_idx = next_ask;
                    }
                    std::cmp::Ordering::Equal => {
                        bid_ord_idx = next_bid;
                        ask_ord_idx = next_ask;
                    }
                }
            }

            // 盘口变化后尝试激活止损买单与止损卖单
            let buy_stop_lvl = state.order_books[sym_idx]
                .as_ref()
                .unwrap()
                .best_idx(BookTreeKind::BuyStop);
            if let Some((_, lvl_idx)) = buy_stop_lvl {
                let stop_price = state.order_books[sym_idx]
                    .as_ref()
                    .unwrap()
                    .market_price_ask();
                activate_stop_orders_at_level(
                    handler,
                    state,
                    sym_idx,
                    BookTreeKind::BuyStop,
                    lvl_idx,
                    stop_price,
                );
            }

            let sell_stop_lvl = state.order_books[sym_idx]
                .as_ref()
                .unwrap()
                .best_idx(BookTreeKind::SellStop);
            if let Some((_, lvl_idx)) = sell_stop_lvl {
                let stop_price = state.order_books[sym_idx]
                    .as_ref()
                    .unwrap()
                    .market_price_bid();
                activate_stop_orders_at_level(
                    handler,
                    state,
                    sym_idx,
                    BookTreeKind::SellStop,
                    lvl_idx,
                    stop_price,
                );
            }
        }

        if !activate_stop_orders(handler, state, sym_idx) {
            break;
        }
    }
}

fn match_market<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    order: &mut Order,
) {
    let best_price = {
        let book = state.order_books[sym_idx].as_ref().unwrap();
        if order.is_buy() {
            book.best_idx(BookTreeKind::Ask).map(|(p, _)| p)
        } else {
            book.best_idx(BookTreeKind::Bid).map(|(p, _)| p)
        }
    };

    let Some(price) = best_price else {
        return;
    };

    order.price = if order.is_buy() {
        price.saturating_add(order.slippage)
    } else {
        price.saturating_sub(order.slippage)
    };

    match_order(handler, state, sym_idx, order);
}

#[inline]
fn match_limit<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    order: &mut Order,
) {
    match_order(handler, state, sym_idx, order);
}

fn match_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    order: &mut Order,
) {
    let opp_kind = if order.is_buy() {
        BookTreeKind::Ask
    } else {
        BookTreeKind::Bid
    };

    loop {
        let Some((lvl_price, lvl_idx)) = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(opp_kind)
        else {
            return;
        };

        let arbitrage = if order.is_buy() {
            order.price >= lvl_price
        } else {
            order.price <= lvl_price
        };
        if !arbitrage {
            return;
        }

        if order.is_fok() || order.is_aon() {
            let chain = {
                let book = state.order_books[sym_idx].as_ref().unwrap();
                calculate_matching_chain_single(
                    book,
                    &state.order_pool,
                    opp_kind,
                    lvl_idx,
                    order.price,
                    order.leaves_quantity,
                )
            };
            if chain == 0 {
                return;
            }

            execute_matching_chain_against_incoming(
                handler, state, sym_idx, opp_kind, lvl_idx, order,
            );
            return;
        }

        let mut executing_idx =
            state.order_books[sym_idx].as_ref().unwrap().level_pool[lvl_idx].head;
        while executing_idx != NONE {
            let (next_idx, exec_order) = {
                let n = &state.order_pool[executing_idx];
                (n.next, n.order)
            };

            if exec_order.is_aon() && exec_order.leaves_quantity > order.leaves_quantity {
                return;
            }

            let qty = exec_order.leaves_quantity.min(order.leaves_quantity);
            let price = exec_order.price;

            handler.on_execute_order(&exec_order, price, qty);
            {
                let book = state.order_books[sym_idx].as_mut().unwrap();
                book.update_last_price(&exec_order, price);
                book.update_matching_price(&exec_order, price);
            }
            state.order_pool[executing_idx].order.executed_quantity += qty;
            let _ = reduce_order_internal(handler, state, exec_order.id, qty, true);

            handler.on_execute_order(order, price, qty);
            {
                let book = state.order_books[sym_idx].as_mut().unwrap();
                book.update_last_price(order, price);
                book.update_matching_price(order, price);
            }
            order.executed_quantity += qty;
            order.leaves_quantity -= qty;
            if order.leaves_quantity == 0 {
                return;
            }

            executing_idx = next_idx;
        }
    }
}

fn activate_stop_orders<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
) -> bool {
    let mut result = false;

    loop {
        let mut activated_any = false;

        // 尝试激活买止损及追踪买止损
        let buy_stop = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(BookTreeKind::BuyStop);
        if let Some((_, lvl_idx)) = buy_stop {
            let p = state.order_books[sym_idx]
                .as_ref()
                .unwrap()
                .market_price_ask();
            if activate_stop_orders_at_level(
                handler,
                state,
                sym_idx,
                BookTreeKind::BuyStop,
                lvl_idx,
                p,
            ) {
                result = true;
                activated_any = true;
            }
        }

        let trailing_buy_stop = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(BookTreeKind::TrailingBuyStop);
        if let Some((_, lvl_idx)) = trailing_buy_stop {
            let p = state.order_books[sym_idx]
                .as_ref()
                .unwrap()
                .market_price_ask();
            if activate_stop_orders_at_level(
                handler,
                state,
                sym_idx,
                BookTreeKind::TrailingBuyStop,
                lvl_idx,
                p,
            ) {
                result = true;
                activated_any = true;
            }
        }

        // 重算追踪买止损（当卖一存在且价格下降时向市场贴近）
        let has_best_ask = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(BookTreeKind::Ask)
            .is_some();
        if has_best_ask {
            recalculate_trailing_stop_price(handler, state, sym_idx, true);
        }

        // 尝试激活卖止损及追踪卖止损
        let sell_stop = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(BookTreeKind::SellStop);
        if let Some((_, lvl_idx)) = sell_stop {
            let p = state.order_books[sym_idx]
                .as_ref()
                .unwrap()
                .market_price_bid();
            if activate_stop_orders_at_level(
                handler,
                state,
                sym_idx,
                BookTreeKind::SellStop,
                lvl_idx,
                p,
            ) {
                result = true;
                activated_any = true;
            }
        }

        let trailing_sell_stop = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(BookTreeKind::TrailingSellStop);
        if let Some((_, lvl_idx)) = trailing_sell_stop {
            let p = state.order_books[sym_idx]
                .as_ref()
                .unwrap()
                .market_price_bid();
            if activate_stop_orders_at_level(
                handler,
                state,
                sym_idx,
                BookTreeKind::TrailingSellStop,
                lvl_idx,
                p,
            ) {
                result = true;
                activated_any = true;
            }
        }

        // 重算追踪卖止损（当买一存在且价格上升时向市场贴近）
        let has_best_bid = state.order_books[sym_idx]
            .as_ref()
            .unwrap()
            .best_idx(BookTreeKind::Bid)
            .is_some();
        if has_best_bid {
            recalculate_trailing_stop_price(handler, state, sym_idx, false);
        }

        if !activated_any {
            break;
        }
    }

    result
}

fn activate_stop_orders_at_level<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    kind: BookTreeKind,
    lvl_idx: u32,
    stop_price: Price,
) -> bool {
    let (lvl_is_bid, lvl_price, head_idx) = {
        let lvl = &state.order_books[sym_idx].as_ref().unwrap().level_pool[lvl_idx];
        (lvl.level.is_bid(), lvl.level.price, lvl.head)
    };

    let arbitrage = if lvl_is_bid {
        stop_price <= lvl_price
    } else {
        stop_price >= lvl_price
    };
    if !arbitrage {
        return false;
    }

    let mut result = false;
    let mut activating_idx = head_idx;
    while activating_idx != NONE {
        let next_idx = state.order_pool[activating_idx].next;
        let order_type = state.order_pool[activating_idx].order.order_type;
        match order_type {
            OrderType::Stop | OrderType::TrailingStop => {
                activate_stop_order(handler, state, sym_idx, kind, activating_idx);
                result = true;
            }
            OrderType::StopLimit | OrderType::TrailingStopLimit => {
                activate_stop_limit_order(handler, state, sym_idx, kind, activating_idx);
                result = true;
            }
            _ => unreachable!("止损档位树中不应出现非止损单"),
        }
        activating_idx = next_idx;
    }

    result
}

fn activate_stop_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    kind: BookTreeKind,
    order_idx: u32,
) {
    {
        let book = state.order_books[sym_idx].as_mut().unwrap();
        book.delete_order_from(kind, order_idx, &mut state.order_pool);
    }

    let mut order = {
        let o = &mut state.order_pool[order_idx].order;
        o.order_type = OrderType::Market;
        o.price = 0;
        o.stop_price = 0;
        o.time_in_force = if o.is_fok() {
            TimeInForce::Fok
        } else {
            TimeInForce::Ioc
        };
        *o
    };

    handler.on_update_order(&order);
    match_market(handler, state, sym_idx, &mut order);
    handler.on_delete_order(&order);

    state.orders.remove(&order.id);
    state.order_pool.remove(order_idx);
}

fn activate_stop_limit_order<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    kind: BookTreeKind,
    order_idx: u32,
) {
    {
        let book = state.order_books[sym_idx].as_mut().unwrap();
        book.delete_order_from(kind, order_idx, &mut state.order_pool);
    }

    let mut order = {
        let o = &mut state.order_pool[order_idx].order;
        o.order_type = OrderType::Limit;
        o.stop_price = 0;
        *o
    };

    handler.on_update_order(&order);
    match_limit(handler, state, sym_idx, &mut order);
    state.order_pool[order_idx].order = order;

    if order.leaves_quantity > 0 && !order.is_ioc() && !order.is_fok() {
        add_resting_order_to_book(handler, state, sym_idx, order_idx);
    } else {
        handler.on_delete_order(&order);
        state.orders.remove(&order.id);
        state.order_pool.remove(order_idx);
    }
}

fn calculate_matching_chain_single(
    book: &OrderBook,
    order_pool: &Slab<OrderNode>,
    kind: BookTreeKind,
    start_lvl_idx: u32,
    price: Price,
    volume: Quantity,
) -> Quantity {
    let mut lvl_opt = Some(start_lvl_idx);
    let mut available: Quantity = 0;

    while let Some(lvl_idx) = lvl_opt {
        let lvl_node: &LevelNode = &book.level_pool[lvl_idx];
        let arbitrage = if lvl_node.level.is_bid() {
            price <= lvl_node.level.price
        } else {
            price >= lvl_node.level.price
        };
        if !arbitrage {
            return 0;
        }

        let mut ord_idx = lvl_node.head;
        while ord_idx != NONE {
            let need = volume - available;
            let o = &order_pool[ord_idx].order;
            let qty = if o.is_aon() {
                o.leaves_quantity
            } else {
                o.leaves_quantity.min(need)
            };
            available += qty;

            if volume == available {
                return available;
            }
            if volume < available {
                return 0;
            }
            ord_idx = order_pool[ord_idx].next;
        }

        lvl_opt = book.next_level_idx(kind, lvl_node.level.price);
    }

    0
}

fn calculate_matching_chain_crossed(
    book: &OrderBook,
    order_pool: &Slab<OrderNode>,
    bid_lvl_idx: u32,
    ask_lvl_idx: u32,
) -> Quantity {
    let mut long_kind = BookTreeKind::Bid;
    let mut short_kind = BookTreeKind::Ask;
    let mut long_lvl_opt = Some(bid_lvl_idx);
    let mut short_lvl_opt = Some(ask_lvl_idx);
    let mut long_ord_idx = book.level_pool[bid_lvl_idx].head;
    let mut short_ord_idx = book.level_pool[ask_lvl_idx].head;

    let mut required = order_pool[long_ord_idx].order.leaves_quantity;
    let mut available: Quantity = 0;

    let long_aon = order_pool[long_ord_idx].order.is_aon();
    let short_aon = order_pool[short_ord_idx].order.is_aon();
    let short_leaves = order_pool[short_ord_idx].order.leaves_quantity;

    if (long_aon && short_aon && short_leaves > required) || (!long_aon && short_aon) {
        required = short_leaves;
        std::mem::swap(&mut long_kind, &mut short_kind);
        std::mem::swap(&mut long_lvl_opt, &mut short_lvl_opt);
        std::mem::swap(&mut long_ord_idx, &mut short_ord_idx);
    }

    while let (Some(l_lvl), Some(s_lvl)) = (long_lvl_opt, short_lvl_opt) {
        let (bid_p, ask_p) = match long_kind {
            BookTreeKind::Bid => (
                book.level_pool[l_lvl].level.price,
                book.level_pool[s_lvl].level.price,
            ),
            _ => (
                book.level_pool[s_lvl].level.price,
                book.level_pool[l_lvl].level.price,
            ),
        };
        if bid_p < ask_p {
            return 0;
        }

        while long_ord_idx != NONE && short_ord_idx != NONE {
            let need = required - available;
            let s_ord = &order_pool[short_ord_idx].order;
            let qty = if s_ord.is_aon() {
                s_ord.leaves_quantity
            } else {
                s_ord.leaves_quantity.min(need)
            };
            available += qty;

            if required == available {
                return required;
            }

            if required < available {
                let next = order_pool[long_ord_idx].next;
                long_ord_idx = short_ord_idx;
                short_ord_idx = next;
                std::mem::swap(&mut required, &mut available);
                std::mem::swap(&mut long_kind, &mut short_kind);
                std::mem::swap(&mut long_lvl_opt, &mut short_lvl_opt);
                continue;
            }

            short_ord_idx = order_pool[short_ord_idx].next;
        }

        if long_ord_idx == NONE {
            let curr_price = book.level_pool[long_lvl_opt.unwrap()].level.price;
            long_lvl_opt = book.next_level_idx(long_kind, curr_price);
            if let Some(next_lvl) = long_lvl_opt {
                long_ord_idx = book.level_pool[next_lvl].head;
            }
        }

        if short_ord_idx == NONE {
            let curr_price = book.level_pool[short_lvl_opt.unwrap()].level.price;
            short_lvl_opt = book.next_level_idx(short_kind, curr_price);
            if let Some(next_lvl) = short_lvl_opt {
                short_ord_idx = book.level_pool[next_lvl].head;
            }
        }
    }

    0
}

fn execute_matching_chain_against_incoming<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    kind: BookTreeKind,
    start_lvl_idx: u32,
    incoming: &mut Order,
) {
    let mut lvl_opt = Some(start_lvl_idx);

    while incoming.leaves_quantity > 0
        && let Some(lvl_idx) = lvl_opt
    {
        let (lvl_price, next_lvl_opt, mut executing_idx) = {
            let book = state.order_books[sym_idx].as_ref().unwrap();
            let lvl = &book.level_pool[lvl_idx];
            (
                lvl.level.price,
                book.next_level_idx(kind, lvl.level.price),
                lvl.head,
            )
        };

        while incoming.leaves_quantity > 0 && executing_idx != NONE {
            let (next_idx, exec_order) = {
                let n = &state.order_pool[executing_idx];
                (n.next, n.order)
            };

            let qty = if exec_order.is_aon() {
                exec_order.leaves_quantity
            } else {
                exec_order.leaves_quantity.min(incoming.leaves_quantity)
            };

            handler.on_execute_order(&exec_order, lvl_price, qty);
            {
                let book = state.order_books[sym_idx].as_mut().unwrap();
                book.update_last_price(&exec_order, lvl_price);
                book.update_matching_price(&exec_order, lvl_price);
            }
            state.order_pool[executing_idx].order.executed_quantity += qty;
            if exec_order.is_aon() {
                let _ = delete_order_internal(handler, state, exec_order.id, true);
            } else {
                let _ = reduce_order_internal(handler, state, exec_order.id, qty, true);
            }

            handler.on_execute_order(incoming, lvl_price, qty);
            {
                let book = state.order_books[sym_idx].as_mut().unwrap();
                book.update_last_price(incoming, lvl_price);
                book.update_matching_price(incoming, lvl_price);
            }
            incoming.executed_quantity += qty;
            incoming.leaves_quantity -= qty;

            executing_idx = next_idx;
        }

        lvl_opt = next_lvl_opt;
    }
}

fn execute_matching_chain<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    kind: BookTreeKind,
    start_lvl_idx: u32,
    price: Price,
    mut volume: Quantity,
) {
    let mut lvl_opt = Some(start_lvl_idx);

    while volume > 0
        && let Some(lvl_idx) = lvl_opt
    {
        let (lvl_price, next_lvl_opt, mut executing_idx) = {
            let book = state.order_books[sym_idx].as_ref().unwrap();
            let lvl = &book.level_pool[lvl_idx];
            (
                lvl.level.price,
                book.next_level_idx(kind, lvl.level.price),
                lvl.head,
            )
        };
        let _ = lvl_price;

        while volume > 0 && executing_idx != NONE {
            let (next_idx, exec_order) = {
                let n = &state.order_pool[executing_idx];
                (n.next, n.order)
            };

            let qty = if exec_order.is_aon() {
                let q = exec_order.leaves_quantity;
                handler.on_execute_order(&exec_order, price, q);
                {
                    let book = state.order_books[sym_idx].as_mut().unwrap();
                    book.update_last_price(&exec_order, price);
                    book.update_matching_price(&exec_order, price);
                }
                state.order_pool[executing_idx].order.executed_quantity += q;
                let _ = delete_order_internal(handler, state, exec_order.id, true);
                q
            } else {
                let q = exec_order.leaves_quantity.min(volume);
                handler.on_execute_order(&exec_order, price, q);
                {
                    let book = state.order_books[sym_idx].as_mut().unwrap();
                    book.update_last_price(&exec_order, price);
                    book.update_matching_price(&exec_order, price);
                }
                state.order_pool[executing_idx].order.executed_quantity += q;
                let _ = reduce_order_internal(handler, state, exec_order.id, q, true);
                q
            };

            volume -= qty;
            executing_idx = next_idx;
        }

        lvl_opt = next_lvl_opt;
    }
}

fn recalculate_trailing_stop_price<H: MarketHandler>(
    handler: &mut H,
    state: &mut EngineState,
    sym_idx: usize,
    for_ask_side: bool,
) {
    let kind = {
        let book = state.order_books[sym_idx].as_mut().unwrap();
        if for_ask_side {
            let old_p = book.trailing_ask_price;
            let new_p = book.market_trailing_stop_price_ask();
            book.trailing_ask_price = new_p;
            if new_p >= old_p {
                return;
            }
            BookTreeKind::TrailingBuyStop
        } else {
            let old_p = book.trailing_bid_price;
            let new_p = book.market_trailing_stop_price_bid();
            book.trailing_bid_price = new_p;
            if new_p <= old_p {
                return;
            }
            BookTreeKind::TrailingSellStop
        }
    };

    let mut previous_idx: Option<u32> = None;
    let mut current_opt = state.order_books[sym_idx]
        .as_ref()
        .unwrap()
        .best_idx(kind)
        .map(|(_, idx)| idx);

    while let Some(curr_idx) = current_opt {
        let mut recalculated = false;
        let mut order_idx = state.order_books[sym_idx].as_ref().unwrap().level_pool[curr_idx].head;

        while order_idx != NONE {
            let next_order_idx = state.order_pool[order_idx].next;
            let old_stop_price = state.order_pool[order_idx].order.stop_price;
            let new_stop_price = {
                let book = state.order_books[sym_idx].as_ref().unwrap();
                book.calculate_trailing_stop_price(&state.order_pool[order_idx].order)
            };

            if new_stop_price != old_stop_price {
                {
                    let book = state.order_books[sym_idx].as_mut().unwrap();
                    book.delete_order_from(kind, order_idx, &mut state.order_pool);
                }

                let updated = {
                    let o = &mut state.order_pool[order_idx].order;
                    match o.order_type {
                        OrderType::TrailingStop => {
                            o.stop_price = new_stop_price;
                        }
                        OrderType::TrailingStopLimit => {
                            let diff = (o.price as i128) - (o.stop_price as i128);
                            o.stop_price = new_stop_price;
                            o.price =
                                (o.stop_price as i128 + diff).clamp(0, u64::MAX as i128) as u64;
                        }
                        _ => unreachable!("追踪止损树中不应存在其他类型订单"),
                    }
                    *o
                };

                handler.on_update_order(&updated);
                add_resting_order_to_book(handler, state, sym_idx, order_idx);
                recalculated = true;
            }

            order_idx = next_order_idx;
        }

        let book = state.order_books[sym_idx].as_ref().unwrap();
        if recalculated {
            current_opt = previous_idx.or_else(|| book.best_idx(kind).map(|(_, idx)| idx));
        } else {
            previous_idx = Some(curr_idx);
            let curr_price = book.level_pool[curr_idx].level.price;
            current_opt = book.next_level_idx(kind, curr_price);
        }
    }
}
