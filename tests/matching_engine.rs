//! 撮合引擎核心集成测试（完整覆盖 16 组撮合场景与订单全生命周期操作）。

use matchcore::{ErrorCode, MarketHandler, MarketManager, Order, OrderBook, Symbol, TimeInForce};

fn setup_market() -> MarketManager {
    let mut market = MarketManager::new().with_matching(true);
    let sym = Symbol::new(0, "TEST");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();
    market
}

fn book_orders(book: &OrderBook) -> (usize, usize) {
    let bid_orders: usize = book.bids().map(|l| l.orders).sum();
    let ask_orders: usize = book.asks().map(|l| l.orders).sum();
    (bid_orders, ask_orders)
}

fn book_volume(book: &OrderBook) -> (u64, u64) {
    let bid_vol: u64 = book.bids().map(|l| l.total_volume).sum();
    let ask_vol: u64 = book.asks().map(|l| l.total_volume).sum();
    (bid_vol, ask_vol)
}

fn book_visible_volume(book: &OrderBook) -> (u64, u64) {
    let bid_vol: u64 = book.bids().map(|l| l.visible_volume).sum();
    let ask_vol: u64 = book.asks().map(|l| l.visible_volume).sum();
    (bid_vol, ask_vol)
}

fn book_stop_orders(book: &OrderBook) -> (usize, usize) {
    let buy: usize = book
        .buy_stop_levels()
        .chain(book.trailing_buy_stop_levels())
        .map(|l| l.orders)
        .sum();
    let sell: usize = book
        .sell_stop_levels()
        .chain(book.trailing_sell_stop_levels())
        .map(|l| l.orders)
        .sum();
    (buy, sell)
}

fn book_stop_volume(book: &OrderBook) -> (u64, u64) {
    let buy: u64 = book
        .buy_stop_levels()
        .chain(book.trailing_buy_stop_levels())
        .map(|l| l.total_volume)
        .sum();
    let sell: u64 = book
        .sell_stop_levels()
        .chain(book.trailing_sell_stop_levels())
        .map(|l| l.total_volume)
        .sum();
    (buy, sell)
}

#[test]
fn test_01_automatic_matching_market_order_and_slippage() {
    let mut market = setup_market();

    for (id, price, qty) in [
        (1, 10, 10),
        (2, 10, 20),
        (3, 10, 30),
        (4, 20, 10),
        (5, 20, 20),
        (6, 20, 30),
        (7, 30, 10),
        (8, 30, 20),
        (9, 30, 30),
    ] {
        market
            .add_order(Order::buy_limit(id, 0, price, qty))
            .unwrap();
    }
    assert_eq!(book_orders(market.order_book(0).unwrap()), (9, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (180, 0));

    for (id, price, qty) in [
        (10, 40, 30),
        (11, 40, 20),
        (12, 40, 10),
        (13, 50, 30),
        (14, 50, 20),
        (15, 50, 10),
        (16, 60, 30),
        (17, 60, 20),
        (18, 60, 10),
    ] {
        market
            .add_order(Order::sell_limit(id, 0, price, qty))
            .unwrap();
    }
    assert_eq!(book_orders(market.order_book(0).unwrap()), (9, 9));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (180, 180));

    // 市价吃单（无滑点限制）
    market.add_order(Order::sell_market(19, 0, 15)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (8, 9));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (165, 180));

    // 市价带滑点保护
    market
        .add_order(Order::sell_market(20, 0, 100).with_slippage(0))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (6, 9));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (120, 180));

    market
        .add_order(Order::buy_market(21, 0, 160).with_slippage(20))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (6, 2));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (120, 20));

    // 扫穿整本订单簿
    market.add_order(Order::sell_market(22, 0, 1000)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 2));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 20));

    market.add_order(Order::buy_market(23, 0, 1000)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_02_automatic_matching_limit_modify_and_replace() {
    let mut market = setup_market();

    for (id, price, qty) in [
        (1, 10, 10),
        (2, 10, 20),
        (3, 10, 30),
        (4, 20, 10),
        (5, 20, 20),
        (6, 20, 30),
        (7, 30, 10),
        (8, 30, 20),
        (9, 30, 30),
    ] {
        market
            .add_order(Order::buy_limit(id, 0, price, qty))
            .unwrap();
    }
    for (id, price, qty) in [
        (10, 40, 30),
        (11, 40, 20),
        (12, 40, 10),
        (13, 50, 30),
        (14, 50, 20),
        (15, 50, 10),
        (16, 60, 30),
        (17, 60, 20),
        (18, 60, 10),
    ] {
        market
            .add_order(Order::sell_limit(id, 0, price, qty))
            .unwrap();
    }

    market.add_order(Order::sell_limit(19, 0, 30, 5)).unwrap();
    market.add_order(Order::sell_limit(20, 0, 30, 25)).unwrap();
    market.add_order(Order::sell_limit(21, 0, 30, 15)).unwrap();
    market.add_order(Order::sell_limit(22, 0, 30, 20)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (6, 10));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (120, 185));

    // 跨多档吃单
    market.add_order(Order::buy_limit(23, 0, 60, 105)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (6, 5));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (120, 80));

    // 改价触发主动成交
    market.modify_order(15, 20, 20).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (5, 4));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (100, 70));

    // 换单触发主动成交并挂单剩余量
    market.replace_order(2, 24, 70, 100).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (5, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (110, 0));
}

#[test]
fn test_03_automatic_matching_ioc_limit_order() {
    let mut market = setup_market();
    market.add_order(Order::buy_limit(1, 0, 10, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 20)).unwrap();
    market.add_order(Order::buy_limit(3, 0, 30, 30)).unwrap();

    market
        .add_order(Order::sell_limit(4, 0, 10, 100).with_tif(TimeInForce::Ioc))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(market.orders_count(), 0);
}

#[test]
fn test_04_automatic_matching_fok_limit_order_filled() {
    let mut market = setup_market();
    market.add_order(Order::buy_limit(1, 0, 10, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 20)).unwrap();
    market.add_order(Order::buy_limit(3, 0, 30, 30)).unwrap();

    market
        .add_order(Order::sell_limit(4, 0, 10, 40).with_tif(TimeInForce::Fok))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (2, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (20, 0));
}

#[test]
fn test_05_automatic_matching_fok_limit_order_killed() {
    let mut market = setup_market();
    market.add_order(Order::buy_limit(1, 0, 10, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 20)).unwrap();
    market.add_order(Order::buy_limit(3, 0, 30, 30)).unwrap();

    market
        .add_order(Order::sell_limit(4, 0, 10, 100).with_tif(TimeInForce::Fok))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (3, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (60, 0));
}

#[test]
fn test_06_automatic_matching_aon_several_levels_full() {
    let mut market = setup_market();
    market
        .add_order(Order::buy_limit(1, 0, 20, 30).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 10)).unwrap();
    market
        .add_order(Order::buy_limit(3, 0, 30, 30).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::buy_limit(4, 0, 30, 10)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (4, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (80, 0));

    market
        .add_order(Order::sell_limit(5, 0, 20, 80).with_tif(TimeInForce::Aon))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_07_automatic_matching_aon_several_levels_partial() {
    let mut market = setup_market();
    market
        .add_order(Order::buy_limit(1, 0, 20, 30).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 10)).unwrap();
    market
        .add_order(Order::buy_limit(3, 0, 30, 30).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::buy_limit(4, 0, 30, 10)).unwrap();

    // 大额 AON 挂单交叉盘口但当前买盘仅 80，暂时保留
    market
        .add_order(Order::sell_limit(5, 0, 20, 100).with_tif(TimeInForce::Aon))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (4, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (80, 100));

    // 新买单补足流动性至 100，触发链式全部撮合
    market
        .add_order(Order::buy_limit(6, 0, 20, 20).with_tif(TimeInForce::Aon))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_08_automatic_matching_aon_complex() {
    let mut market = setup_market();
    market
        .add_order(Order::buy_limit(1, 0, 10, 20).with_tif(TimeInForce::Aon))
        .unwrap();
    market
        .add_order(Order::sell_limit(2, 0, 10, 10).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::sell_limit(3, 0, 10, 5)).unwrap();
    market
        .add_order(Order::sell_limit(4, 0, 10, 15).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::buy_limit(5, 0, 10, 5)).unwrap();
    market
        .add_order(Order::buy_limit(6, 0, 10, 20).with_tif(TimeInForce::Aon))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (3, 3));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (45, 30));

    market.add_order(Order::sell_limit(7, 0, 10, 15)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_09_automatic_matching_hidden_and_iceberg() {
    let mut market = setup_market();
    market
        .add_order(Order::buy_limit(1, 0, 10, 10).with_max_visible_quantity(5))
        .unwrap();
    market
        .add_order(Order::buy_limit(2, 0, 20, 20).with_max_visible_quantity(10))
        .unwrap();
    market
        .add_order(Order::buy_limit(3, 0, 30, 30).with_max_visible_quantity(15))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (3, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (60, 0));
    assert_eq!(book_visible_volume(market.order_book(0).unwrap()), (30, 0));

    market.add_order(Order::sell_market(4, 0, 55)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (5, 0));
    assert_eq!(book_visible_volume(market.order_book(0).unwrap()), (5, 0));
}

#[test]
fn test_10_automatic_matching_stop_order() {
    let mut market = setup_market();
    market.add_order(Order::buy_limit(1, 0, 10, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 20)).unwrap();
    market.add_order(Order::buy_limit(3, 0, 30, 30)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (3, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (60, 0));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (0, 0));

    // 触发价 40 >= 最优买价 30，立即转为市价卖单扫空买盘
    market.add_order(Order::sell_stop(4, 0, 40, 60)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (0, 0));

    market.add_order(Order::sell_limit(5, 0, 30, 30)).unwrap();
    market.add_order(Order::buy_stop(6, 0, 40, 40)).unwrap();
    market.add_order(Order::sell_limit(7, 0, 60, 60)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 2));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 90));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (1, 0));
    assert_eq!(book_stop_volume(market.order_book(0).unwrap()), (40, 0));

    // 买单吃光卖 30 后新卖一抬升至 60 (>=40)，激活买止损 6 并部分吃掉卖 60
    market.add_order(Order::buy_limit(8, 0, 40, 40)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (10, 20));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_stop_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_11_automatic_matching_stop_order_empty_market() {
    let mut market = setup_market();

    market.add_order(Order::sell_stop(1, 0, 10, 10)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (0, 0));

    market.add_order(Order::buy_stop(2, 0, 20, 20)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_12_automatic_matching_stop_limit_order() {
    let mut market = setup_market();
    market.add_order(Order::buy_limit(1, 0, 10, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 20, 20)).unwrap();
    market.add_order(Order::buy_limit(3, 0, 30, 30)).unwrap();

    market
        .add_order(Order::sell_stop_limit(4, 0, 40, 20, 40))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (2, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (20, 0));

    market
        .add_order(Order::sell_stop_limit(5, 0, 30, 10, 30))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 10));

    market
        .add_order(Order::buy_stop_limit(6, 0, 20, 10, 10))
        .unwrap();
    market.add_order(Order::sell_limit(7, 0, 20, 20)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 2));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 30));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (1, 0));
    assert_eq!(book_stop_volume(market.order_book(0).unwrap()), (10, 0));

    // 使用唯一订单 ID 8 吃单并触发止损限价单 6
    market.add_order(Order::buy_limit(8, 0, 20, 30)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (10, 0));
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_stop_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_13_automatic_matching_stop_limit_empty_market() {
    let mut market = setup_market();

    market
        .add_order(Order::sell_stop_limit(1, 0, 10, 30, 30))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 30));
    market.delete_order(1).unwrap();

    market
        .add_order(Order::buy_stop_limit(2, 0, 30, 10, 10))
        .unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (10, 0));
    market.delete_order(2).unwrap();
}

#[test]
fn test_14_automatic_matching_trailing_stop_order() {
    let mut market = setup_market();

    market.add_order(Order::buy_limit(1, 0, 100, 20)).unwrap();
    market.add_order(Order::sell_limit(2, 0, 200, 20)).unwrap();
    market.add_order(Order::sell_market(3, 0, 10)).unwrap();
    market.add_order(Order::buy_market(4, 0, 10)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (10, 10));

    // 加入绝对追踪买止损与百分比追踪卖止损限价单
    market
        .add_order(Order::trailing_buy_stop(5, 0, 1000, 10, 10, 5))
        .unwrap();
    market
        .add_order(Order::trailing_sell_stop_limit(
            6, 0, 0, 10, 10, -1000, -500,
        ))
        .unwrap();
    assert_eq!(market.order(5).unwrap().stop_price, 210);
    assert_eq!(market.order(6).unwrap().stop_price, 90);
    assert_eq!(market.order(6).unwrap().price, 100);
    assert_eq!(book_stop_orders(market.order_book(0).unwrap()), (1, 1));
    assert_eq!(book_stop_volume(market.order_book(0).unwrap()), (10, 10));

    // 买一向上移动（步长未达 5% 不调价 -> 达标后同步上移止损价和限价）
    market.modify_order(1, 103, 20).unwrap();
    assert_eq!(market.order(6).unwrap().stop_price, 90);
    assert_eq!(market.order(6).unwrap().price, 100);
    market.modify_order(1, 120, 20).unwrap();
    assert_eq!(market.order(6).unwrap().stop_price, 108);
    assert_eq!(market.order(6).unwrap().price, 118);

    // 卖一移动但 last_ask_price 仍为 200，追踪买止损维持 210
    market.modify_order(2, 197, 20).unwrap();
    assert_eq!(market.order(5).unwrap().stop_price, 210);
    market.modify_order(2, 180, 20).unwrap();
    assert_eq!(market.order(5).unwrap().stop_price, 210);

    // 新成交刷新 last_ask_price 后，追踪买止损跟随下移
    market.modify_order(2, 197, 20).unwrap();
    market.add_order(Order::buy_market(7, 0, 10)).unwrap();
    assert_eq!(market.order(5).unwrap().stop_price, 210);
    market.modify_order(2, 180, 20).unwrap();
    market.add_order(Order::buy_market(8, 0, 10)).unwrap();
    assert_eq!(market.order(5).unwrap().stop_price, 190);
}

#[test]
fn test_15_in_flight_mitigation() {
    let mut market = setup_market();

    market.add_order(Order::buy_limit(1, 0, 10, 100)).unwrap();
    market.add_order(Order::sell_limit(2, 0, 20, 100)).unwrap();
    market.add_order(Order::sell_limit(3, 0, 10, 20)).unwrap();
    market.add_order(Order::buy_limit(4, 0, 20, 20)).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (80, 80));

    // 已各成交 20，将买单总量改至 150 -> 剩余 130；卖单总量改至 50 -> 剩余 30
    market.mitigate_order(1, 10, 150).unwrap();
    market.mitigate_order(2, 20, 50).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (1, 1));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (130, 30));

    // 目标总量 <= 已成交量 20，剩余委托全部撤销
    market.mitigate_order(1, 10, 20).unwrap();
    market.mitigate_order(2, 20, 10).unwrap();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (0, 0));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (0, 0));
}

#[test]
fn test_16_manual_matching() {
    let mut market = MarketManager::new();
    let sym = Symbol::new(0, "TEST");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();

    for (id, price, qty) in [
        (1, 10, 10),
        (2, 10, 20),
        (3, 10, 30),
        (4, 20, 10),
        (5, 20, 20),
        (6, 20, 30),
        (7, 30, 10),
        (8, 30, 20),
        (9, 30, 30),
    ] {
        market
            .add_order(Order::buy_limit(id, 0, price, qty))
            .unwrap();
    }
    for (id, price, qty) in [
        (10, 10, 30),
        (11, 10, 20),
        (12, 10, 10),
        (13, 20, 30),
        (14, 20, 25),
        (15, 20, 10),
        (16, 30, 30),
        (17, 30, 20),
        (18, 30, 10),
    ] {
        market
            .add_order(Order::sell_limit(id, 0, price, qty))
            .unwrap();
    }
    assert_eq!(book_orders(market.order_book(0).unwrap()), (9, 9));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (180, 185));

    market.match_all();
    assert_eq!(book_orders(market.order_book(0).unwrap()), (3, 4));
    assert_eq!(book_volume(market.order_book(0).unwrap()), (60, 65));
    // 卖 20 档位按 FIFO 应依次吃完 13(30)、14(25) 并部分成交 15(5/10)，仅剩最后入簿的 15
    assert!(market.order(13).is_none());
    assert!(market.order(14).is_none());
    assert_eq!(market.order(15).unwrap().leaves_quantity, 5);
}

#[test]
fn test_manual_matching_preserves_strict_fifo_priority() {
    #[derive(Default)]
    struct ExecTracker {
        executions: Vec<(u64, u64, u64)>,
    }

    impl MarketHandler for ExecTracker {
        fn on_execute_order(&mut self, order: &Order, price: u64, quantity: u64) {
            self.executions.push((order.id, price, quantity));
        }
    }

    let mut market = MarketManager::with_handler(ExecTracker::default());
    let sym = Symbol::new(0, "FIFO");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();

    // 同价位 100：买盘 [B1(10), B2(10)]，卖盘 [A1(30), A2(10)]
    market.add_order(Order::buy_limit(1, 0, 100, 10)).unwrap();
    market.add_order(Order::buy_limit(2, 0, 100, 10)).unwrap();
    market.add_order(Order::sell_limit(3, 0, 100, 30)).unwrap();
    market.add_order(Order::sell_limit(4, 0, 100, 10)).unwrap();

    market.match_all();

    // A1(30) 必须先被 B1(10) 与 B2(10) 连续成交至剩余 10，绝不能跳过 A1 去成交 A2
    assert!(market.order(1).is_none());
    assert!(market.order(2).is_none());
    assert_eq!(market.order(3).unwrap().leaves_quantity, 10);
    assert_eq!(market.order(3).unwrap().executed_quantity, 20);
    assert_eq!(market.order(4).unwrap().leaves_quantity, 10);
    assert_eq!(market.order(4).unwrap().executed_quantity, 0);
    assert_eq!(
        market.handler().executions,
        vec![(1, 100, 10), (3, 100, 10), (2, 100, 10), (3, 100, 10)]
    );
}

#[test]
fn test_fok_and_aon_execute_at_resting_level_prices_including_market_fok() {
    #[derive(Default)]
    struct ExecTracker {
        executions: Vec<(u64, u64, u64)>,
    }

    impl MarketHandler for ExecTracker {
        fn on_execute_order(&mut self, order: &Order, price: u64, quantity: u64) {
            self.executions.push((order.id, price, quantity));
        }
    }

    let mut market = MarketManager::with_handler(ExecTracker::default()).with_matching(true);
    let sym = Symbol::new(0, "FOK");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();

    // 1. 无滑点市价买单 FOK 跨两档成交：必须按对手盘挂单价 80、90 成交，绝不能出现 u64::MAX
    market.add_order(Order::sell_limit(1, 0, 80, 30)).unwrap();
    market.add_order(Order::sell_limit(2, 0, 90, 40)).unwrap();
    market
        .add_order(Order::buy_market(3, 0, 50).with_tif(TimeInForce::Fok))
        .unwrap();

    assert_eq!(
        market.handler().executions,
        vec![(1, 80, 30), (3, 80, 30), (2, 90, 20), (3, 90, 20)]
    );
    let book = market.order_book(0).unwrap();
    assert_eq!(book.last_bid_price(), Some(90));
    assert_eq!(book.last_ask_price(), Some(90));
    assert_eq!(book.best_ask().unwrap().total_volume, 20);

    // 2. 无滑点市价卖单 FOK 跨两档成交：必须按对手盘挂单价 70、60 成交，绝不能出现 0
    market.handler_mut().executions.clear();
    market.add_order(Order::buy_limit(4, 0, 70, 15)).unwrap();
    market.add_order(Order::buy_limit(5, 0, 60, 25)).unwrap();
    market
        .add_order(Order::sell_market(6, 0, 30).with_tif(TimeInForce::Fok))
        .unwrap();

    assert_eq!(
        market.handler().executions,
        vec![(4, 70, 15), (6, 70, 15), (5, 60, 15), (6, 60, 15)]
    );
    let book = market.order_book(0).unwrap();
    assert_eq!(book.last_bid_price(), Some(60));
    assert_eq!(book.last_ask_price(), Some(60));
    assert_eq!(book.best_bid().unwrap().total_volume, 10);

    // 3. 跨多档限价 FOK/AON 吃单按各档挂单价享受价格改善
    market.handler_mut().executions.clear();
    market
        .add_order(Order::sell_limit(7, 0, 100, 30).with_tif(TimeInForce::Aon))
        .unwrap();
    // 卖盘当前为：90(20) + 100(30 AON)，用限价 120 的 FOK 买 50
    market
        .add_order(Order::buy_limit(8, 0, 120, 50).with_tif(TimeInForce::Fok))
        .unwrap();
    assert_eq!(
        market.handler().executions,
        vec![(2, 90, 20), (8, 90, 20), (7, 100, 30), (8, 100, 30)]
    );
    assert!(market.order_book(0).unwrap().best_ask().is_none());
}

#[test]
fn test_full_fill_delete_callback_consistency_and_modify_type_guard() {
    #[derive(Default)]
    struct LifecycleTracker {
        deleted: Vec<(u64, u64, u64)>, // (id, executed_quantity, leaves_quantity)
        modify_failed: Vec<(u64, ErrorCode)>,
    }

    impl MarketHandler for LifecycleTracker {
        fn on_delete_order(&mut self, order: &Order) {
            self.deleted
                .push((order.id, order.executed_quantity, order.leaves_quantity));
        }

        fn on_modify_order_failed(&mut self, id: u64, _p: u64, _q: u64, error: ErrorCode) {
            self.modify_failed.push((id, error));
        }
    }

    // 1. 手动撮合 match_book 全成交时，on_delete_order 的 leaves_quantity 必须为 0
    let mut market = MarketManager::with_handler(LifecycleTracker::default());
    let sym = Symbol::new(0, "CONSIST");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();

    market.add_order(Order::buy_limit(1, 0, 100, 10)).unwrap();
    market.add_order(Order::sell_limit(2, 0, 100, 25)).unwrap();
    market.match_all();
    assert_eq!(market.handler().deleted, vec![(1, 10, 0)]);

    // 2. AON 链式全成交（交叉盘口与 FOK 吃单）时，on_delete_order 的 leaves_quantity 也必须为 0
    market.handler_mut().deleted.clear();
    market.enable_matching();
    market.delete_order(2).unwrap();
    market.handler_mut().deleted.clear();

    market
        .add_order(Order::buy_limit(10, 0, 100, 20).with_tif(TimeInForce::Aon))
        .unwrap();
    market
        .add_order(Order::sell_limit(11, 0, 100, 20).with_tif(TimeInForce::Fok))
        .unwrap();
    assert_eq!(market.handler().deleted, vec![(10, 20, 0), (11, 20, 0)]);

    market.handler_mut().deleted.clear();
    market
        .add_order(Order::buy_limit(20, 0, 100, 30).with_tif(TimeInForce::Aon))
        .unwrap();
    market
        .add_order(Order::sell_limit(21, 0, 100, 10).with_tif(TimeInForce::Aon))
        .unwrap();
    market.add_order(Order::sell_limit(22, 0, 100, 20)).unwrap();
    assert!(market.handler().deleted.contains(&(20, 30, 0)));
    assert!(market.handler().deleted.contains(&(21, 10, 0)));
    assert!(market.handler().deleted.contains(&(22, 20, 0)));

    // 3. modify_order / mitigate_order 对非限价单（如止损单、止损限价单）返回 OrderTypeInvalid
    market.add_order(Order::sell_limit(30, 0, 100, 10)).unwrap();
    market.add_order(Order::buy_stop(31, 0, 120, 10)).unwrap();
    market
        .add_order(Order::buy_stop_limit(32, 0, 125, 130, 10))
        .unwrap();

    assert_eq!(
        market.modify_order(31, 121, 15),
        Err(ErrorCode::OrderTypeInvalid)
    );
    assert_eq!(
        market.mitigate_order(32, 131, 15),
        Err(ErrorCode::OrderTypeInvalid)
    );
    // 止损单状态未被破坏
    assert_eq!(market.order(31).unwrap().price, 0);
    assert_eq!(market.order(31).unwrap().stop_price, 120);
    assert_eq!(market.order(32).unwrap().price, 130);
    assert_eq!(market.order(32).unwrap().stop_price, 125);
    assert_eq!(
        market.handler().modify_failed,
        vec![
            (31, ErrorCode::OrderTypeInvalid),
            (32, ErrorCode::OrderTypeInvalid),
        ]
    );
}

#[test]
fn test_delete_order_book_and_delete_symbol_cascade_cleanup_and_callbacks() {
    #[derive(Debug, PartialEq, Eq)]
    enum Deleted {
        Order(u64),
        Book(u32),
        Symbol(u32),
    }

    #[derive(Default)]
    struct TeardownTracker {
        events: Vec<Deleted>,
    }

    impl MarketHandler for TeardownTracker {
        fn on_delete_order(&mut self, order: &Order) {
            self.events.push(Deleted::Order(order.id));
        }
        fn on_delete_order_book(&mut self, book: &OrderBook) {
            self.events.push(Deleted::Book(book.symbol().id));
        }
        fn on_delete_symbol(&mut self, symbol: &Symbol) {
            self.events.push(Deleted::Symbol(symbol.id));
        }
    }

    let mut market = MarketManager::with_handler(TeardownTracker::default()).with_matching(true);
    let sym0 = Symbol::new(0, "BTCUSDT");
    let sym1 = Symbol::new(1, "ETHUSDT");
    market.add_symbol(sym0).unwrap();
    market.add_order_book(sym0).unwrap();
    market.add_symbol(sym1).unwrap();
    market.add_order_book(sym1).unwrap();

    // 在标的 0 挂入限价单、止损单、追踪止损单，在标的 1 挂入一笔对照订单
    market.add_order(Order::buy_limit(1, 0, 100, 10)).unwrap();
    market.add_order(Order::sell_limit(2, 0, 120, 10)).unwrap();
    market.add_order(Order::buy_stop(3, 0, 150, 5)).unwrap();
    market
        .add_order(Order::trailing_sell_stop(4, 0, 80, 5, 10, 5))
        .unwrap();
    market.add_order(Order::buy_limit(100, 1, 200, 10)).unwrap();
    assert_eq!(market.orders_count(), 5);

    // 1. 删除标的 0 的订单簿：应清理 1..=4 并触发 on_delete_order 后触发 on_delete_order_book，且不影响标的 1
    market.delete_order_book(0).unwrap();
    assert_eq!(market.orders_count(), 1);
    assert!(market.order(1).is_none());
    assert!(market.order(2).is_none());
    assert!(market.order(3).is_none());
    assert!(market.order(4).is_none());
    assert!(market.order(100).is_some());
    assert_eq!(market.handler().events.len(), 5);
    assert_eq!(market.handler().events.last(), Some(&Deleted::Book(0)));
    for id in [1, 2, 3, 4] {
        assert!(market.handler().events.contains(&Deleted::Order(id)));
    }

    // 先删簿再删标的：按标准顺序仅触发 on_delete_symbol
    market.handler_mut().events.clear();
    market.delete_symbol(0).unwrap();
    assert_eq!(market.handler().events, vec![Deleted::Symbol(0)]);

    // 2. 直接删除仍有关联订单簿的标的 1：级联删单 -> 删簿 -> 删标的
    market.handler_mut().events.clear();
    market.delete_symbol(1).unwrap();
    assert_eq!(market.orders_count(), 0);
    assert!(market.order_book(1).is_none());
    assert!(market.symbol(1).is_none());
    assert_eq!(
        market.handler().events,
        vec![Deleted::Order(100), Deleted::Book(1), Deleted::Symbol(1)]
    );

    // 删除不存在的标的返回 SymbolNotFound
    assert_eq!(market.delete_symbol(1), Err(ErrorCode::SymbolNotFound));
}

#[test]
fn test_lifecycle_errors_and_execution_replay() {
    #[derive(Default)]
    struct FailTracker {
        failed_ops: Vec<(&'static str, ErrorCode)>,
        executions: Vec<(u64, u64, u64)>,
    }

    impl MarketHandler for FailTracker {
        fn on_add_order_failed(&mut self, _order: &Order, error: ErrorCode) {
            self.failed_ops.push(("add", error));
        }
        fn on_reduce_order_failed(&mut self, _id: u64, _qty: u64, error: ErrorCode) {
            self.failed_ops.push(("reduce", error));
        }
        fn on_modify_order_failed(&mut self, _id: u64, _p: u64, _q: u64, error: ErrorCode) {
            self.failed_ops.push(("modify", error));
        }
        fn on_replace_order_failed(
            &mut self,
            _id: u64,
            _new_id: u64,
            _p: u64,
            _q: u64,
            error: ErrorCode,
        ) {
            self.failed_ops.push(("replace", error));
        }
        fn on_delete_order_failed(&mut self, _id: u64, error: ErrorCode) {
            self.failed_ops.push(("delete", error));
        }
        fn on_execute_order(&mut self, order: &Order, price: u64, quantity: u64) {
            self.executions.push((order.id, price, quantity));
        }
    }

    let mut market = MarketManager::with_handler(FailTracker::default()).with_matching(true);
    let sym = Symbol::new(0, "BTCUSDT");
    assert_eq!(market.add_order_book(sym), Err(ErrorCode::SymbolNotFound));
    market.add_symbol(sym).unwrap();
    assert_eq!(market.add_symbol(sym), Err(ErrorCode::SymbolDuplicate));
    market.add_order_book(sym).unwrap();
    assert_eq!(
        market.add_order_book(sym),
        Err(ErrorCode::OrderBookDuplicate)
    );

    market.add_order(Order::buy_limit(1, 0, 100, 10)).unwrap();
    assert_eq!(
        market.add_order(Order::buy_limit(1, 0, 100, 5)),
        Err(ErrorCode::OrderDuplicate)
    );
    assert_eq!(
        market.add_order(Order::buy_limit(2, 99, 100, 5)),
        Err(ErrorCode::OrderBookNotFound)
    );
    assert_eq!(
        market.reduce_order(1, 0),
        Err(ErrorCode::OrderQuantityInvalid)
    );
    assert_eq!(market.reduce_order(999, 5), Err(ErrorCode::OrderNotFound));
    assert_eq!(
        market.modify_order(0, 100, 5),
        Err(ErrorCode::OrderIdInvalid)
    );
    assert_eq!(market.replace_order(1, 1, 105, 8), Ok(()));
    market.add_order(Order::sell_limit(2, 0, 120, 10)).unwrap();
    // replace_order 目标新 ID 冲突时必须提前报错且不销毁原订单
    assert_eq!(
        market.replace_order(1, 2, 105, 8),
        Err(ErrorCode::OrderDuplicate)
    );
    assert_eq!(market.order(1).unwrap().price, 105);

    // 外部成交回报回放
    market.execute_order(1, 3).unwrap();
    assert_eq!(market.order(1).unwrap().leaves_quantity, 5);
    market.execute_order_at(1, 106, 5).unwrap();
    assert!(market.order(1).is_none());

    assert_eq!(market.delete_order(1), Err(ErrorCode::OrderNotFound));

    assert_eq!(market.handler().executions, vec![(1, 105, 3), (1, 106, 5)]);
    assert_eq!(
        market.handler().failed_ops,
        vec![
            ("add", ErrorCode::OrderDuplicate),
            ("add", ErrorCode::OrderBookNotFound),
            ("reduce", ErrorCode::OrderQuantityInvalid),
            ("reduce", ErrorCode::OrderNotFound),
            ("modify", ErrorCode::OrderIdInvalid),
            ("replace", ErrorCode::OrderDuplicate),
            ("delete", ErrorCode::OrderNotFound),
        ]
    );
}
