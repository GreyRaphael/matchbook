//! 做市商双边报价（`add_quote`）原子性与撮合语义专项测试。

use matchbook::{ErrorCode, Level, MarketHandler, MarketManager, Order, OrderBook, Quote, Symbol};

#[derive(Debug, PartialEq, Eq)]
enum Event {
    AddQuote(u64),
    AddQuoteFailed(u64, ErrorCode),
    AddOrder(u64),
    UpdateOrder(u64),
    DeleteOrder(u64),
    ExecuteOrder(u64, u64, u64),
    AddLevel(u64, u64),
    UpdateLevel(u64, u64),
    DeleteLevel(u64),
}

#[derive(Default)]
struct RecordingHandler {
    events: Vec<Event>,
}

impl MarketHandler for RecordingHandler {
    fn on_add_level(&mut self, _book: &OrderBook, level: &Level, _top: bool) {
        self.events
            .push(Event::AddLevel(level.price, level.total_volume));
    }

    fn on_update_level(&mut self, _book: &OrderBook, level: &Level, _top: bool) {
        self.events
            .push(Event::UpdateLevel(level.price, level.total_volume));
    }

    fn on_delete_level(&mut self, _book: &OrderBook, level: &Level, _top: bool) {
        self.events.push(Event::DeleteLevel(level.price));
    }

    fn on_add_order(&mut self, order: &Order) {
        self.events.push(Event::AddOrder(order.id));
    }

    fn on_update_order(&mut self, order: &Order) {
        self.events.push(Event::UpdateOrder(order.id));
    }

    fn on_delete_order(&mut self, order: &Order) {
        self.events.push(Event::DeleteOrder(order.id));
    }

    fn on_execute_order(&mut self, order: &Order, price: u64, quantity: u64) {
        self.events
            .push(Event::ExecuteOrder(order.id, price, quantity));
    }

    fn on_add_quote(&mut self, quote: &Quote) {
        self.events.push(Event::AddQuote(quote.id));
    }

    fn on_add_quote_failed(&mut self, quote: &Quote, error: ErrorCode) {
        self.events.push(Event::AddQuoteFailed(quote.id, error));
    }
}

fn setup_quote_engine() -> MarketManager<RecordingHandler> {
    let mut market = MarketManager::with_handler(RecordingHandler::default()).with_matching(true);
    let sym = Symbol::new(0, "ETHUSDT");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();
    market
}

#[test]
fn quote_resting_triggers_quote_and_two_add_orders_in_order() {
    let mut market = setup_quote_engine();
    let quote = Quote::new(1000, 101, 102, 0, 2990, 3010, 15, 25);

    market.add_quote(quote).unwrap();

    assert_eq!(
        market.handler().events,
        vec![
            Event::AddQuote(1000),
            Event::AddOrder(101),
            Event::AddLevel(2990, 15),
            Event::AddOrder(102),
            Event::AddLevel(3010, 25),
        ]
    );

    let book = market.order_book(0).unwrap();
    assert_eq!(book.best_bid().unwrap().price, 2990);
    assert_eq!(book.best_bid().unwrap().total_volume, 15);
    assert_eq!(book.best_ask().unwrap().price, 3010);
    assert_eq!(book.best_ask().unwrap().total_volume, 25);
    assert_eq!(market.orders_count(), 2);
}

#[test]
fn quote_immediately_executes_crossing_legs_and_rests_remainder() {
    let mut market = setup_quote_engine();
    market.add_order(Order::sell_limit(1, 0, 3000, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 3020, 5)).unwrap();
    // 此时盘口已存在买 3020(5)、卖 3000(10) -> 自动撮合后，剩余卖 3000(5)
    assert_eq!(
        market
            .order_book(0)
            .unwrap()
            .best_ask()
            .unwrap()
            .total_volume,
        5
    );

    market.handler_mut().events.clear();
    // 报价买价 3005 吃掉卖 3000(5) 并挂出剩余买单 3005(10)，卖价 3015 挂单
    let quote = Quote::new(2000, 201, 202, 0, 3005, 3015, 15, 20);
    market.add_quote(quote).unwrap();

    assert!(
        market
            .handler()
            .events
            .starts_with(&[Event::AddQuote(2000), Event::AddOrder(201)])
    );
    assert!(
        market
            .handler()
            .events
            .contains(&Event::ExecuteOrder(201, 3000, 5))
    );
    assert!(market.handler().events.contains(&Event::AddOrder(202)));

    let book = market.order_book(0).unwrap();
    assert_eq!(book.best_bid().unwrap().price, 3005);
    assert_eq!(book.best_bid().unwrap().total_volume, 10);
    assert_eq!(book.best_ask().unwrap().price, 3015);
    assert_eq!(book.best_ask().unwrap().total_volume, 20);
}

#[test]
fn quote_atomic_rejection_never_pollutes_order_book_or_self_trades() {
    let mut market = setup_quote_engine();
    market.add_order(Order::buy_limit(50, 0, 2900, 10)).unwrap();
    market.handler_mut().events.clear();

    // 1. 订单簿不存在
    let q_no_book = Quote::new(1, 10, 11, 99, 100, 105, 10, 10);
    assert_eq!(
        market.add_quote(q_no_book),
        Err(ErrorCode::OrderBookNotFound)
    );

    // 2. 买价 == 卖价（锁价拒绝）
    let q_locked = Quote::new(2, 12, 13, 0, 100, 100, 10, 10);
    assert_eq!(
        market.add_quote(q_locked),
        Err(ErrorCode::OrderParameterInvalid)
    );

    // 3. 买价 > 卖价（禁止自成交）
    let q_crossed = Quote::new(3, 14, 15, 0, 105, 100, 10, 10);
    assert_eq!(
        market.add_quote(q_crossed),
        Err(ErrorCode::OrderParameterInvalid)
    );

    // 4. 买卖双腿使用相同订单 ID
    let q_same_id = Quote::new(4, 16, 16, 0, 100, 105, 10, 10);
    assert_eq!(market.add_quote(q_same_id), Err(ErrorCode::OrderIdInvalid));

    // 5. 任一条腿订单 ID 与在簿订单重复（不能产生单边挂单！）
    let q_dup_bid = Quote::new(5, 50, 51, 0, 100, 105, 10, 10);
    assert_eq!(market.add_quote(q_dup_bid), Err(ErrorCode::OrderDuplicate));
    let q_dup_ask = Quote::new(6, 52, 50, 0, 100, 105, 10, 10);
    assert_eq!(market.add_quote(q_dup_ask), Err(ErrorCode::OrderDuplicate));

    // 6. 委托数量为 0 或订单 ID 为 0
    let q_zero_qty = Quote::new(7, 53, 54, 0, 100, 105, 10, 0);
    assert_eq!(
        market.add_quote(q_zero_qty),
        Err(ErrorCode::OrderQuantityInvalid)
    );
    let q_zero_id = Quote::new(8, 0, 55, 0, 100, 105, 10, 10);
    assert_eq!(market.add_quote(q_zero_id), Err(ErrorCode::OrderIdInvalid));

    // 校验全过程仅有 AddQuoteFailed 事件，无任何 AddQuote / AddOrder / 成交事件产生
    assert_eq!(
        market.handler().events,
        vec![
            Event::AddQuoteFailed(1, ErrorCode::OrderBookNotFound),
            Event::AddQuoteFailed(2, ErrorCode::OrderParameterInvalid),
            Event::AddQuoteFailed(3, ErrorCode::OrderParameterInvalid),
            Event::AddQuoteFailed(4, ErrorCode::OrderIdInvalid),
            Event::AddQuoteFailed(5, ErrorCode::OrderDuplicate),
            Event::AddQuoteFailed(6, ErrorCode::OrderDuplicate),
            Event::AddQuoteFailed(7, ErrorCode::OrderQuantityInvalid),
            Event::AddQuoteFailed(8, ErrorCode::OrderIdInvalid),
        ]
    );

    // 盘口保持原状（仅剩初始买单 50）
    assert_eq!(market.orders_count(), 1);
    assert!(market.order(51).is_none());
    assert!(market.order(52).is_none());
    let book = market.order_book(0).unwrap();
    assert_eq!(book.bids_count(), 1);
    assert_eq!(book.asks_count(), 0);
}
