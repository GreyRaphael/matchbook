//! 示例 3：全订单类型与特殊委托策略演示
//!
//! 涵盖：IOC、FOK、AON、隐藏单（Hidden）、冰山单（Iceberg）、市价滑点保护、
//! 止损单（Stop）以及追踪止损单（TrailingStop）。
//!
//! 运行方式：
//! `cargo run --example 03_order_types`

use matchbook::{MarketManager, Order, Symbol, TimeInForce};

fn reset_book() -> MarketManager {
    let mut engine = MarketManager::new().with_matching(true);
    let sym = Symbol::new(0, "SOLUSDT");
    engine.add_symbol(sym).unwrap();
    engine.add_order_book(sym).unwrap();
    engine
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. IOC（立即成交否则撤销剩余）
    let mut engine = reset_book();
    engine.add_order(Order::sell_limit(1, 0, 100, 10))?;
    engine.add_order(Order::buy_limit(2, 0, 100, 25).with_tif(TimeInForce::Ioc))?;
    println!(
        "[1. IOC] 成交 10 后剩余 15 自动撤销，当前活跃挂单数={}",
        engine.orders_count()
    );

    // 2. FOK（全部立即成交否则整单撤销）
    let mut engine = reset_book();
    engine.add_order(Order::sell_limit(1, 0, 100, 10))?;
    engine.add_order(Order::buy_limit(2, 0, 100, 15).with_tif(TimeInForce::Fok))?;
    println!(
        "[2. FOK 未满足] 卖盘不足 15，整单被撤，卖一剩余量={}",
        engine
            .order_book(0)
            .unwrap()
            .best_ask()
            .unwrap()
            .total_volume
    );

    // 3. AON（全额成交才执行，不足则留簿等待）
    let mut engine = reset_book();
    engine.add_order(Order::sell_limit(1, 0, 100, 10))?;
    engine.add_order(Order::buy_limit(2, 0, 100, 15).with_tif(TimeInForce::Aon))?;
    println!(
        "[3. AON 等待中] 挂单量={:?}，补足 5 手卖单后触发整单成交...",
        engine.orders_count()
    );
    engine.add_order(Order::sell_limit(3, 0, 100, 5))?;
    println!("[3. AON 已成交] 当前活跃挂单数={}", engine.orders_count());

    // 4. 隐藏单（Hidden）与冰山单（Iceberg）
    let mut engine = reset_book();
    engine.add_order(Order::buy_limit(1, 0, 95, 50).with_max_visible_quantity(10))?;
    engine.add_order(Order::buy_limit(2, 0, 95, 30).with_max_visible_quantity(0))?;
    let best_bid = engine.order_book(0).unwrap().best_bid().unwrap();
    println!(
        "[4. 冰山+隐藏单] 买一总量={} 可见量={} 隐藏量={}",
        best_bid.total_volume, best_bid.visible_volume, best_bid.hidden_volume
    );

    // 5. 市价单滑点保护（仅在最优卖价 + slippage 范围内成交）
    let mut engine = reset_book();
    engine.add_order(Order::sell_limit(1, 0, 100, 10))?;
    engine.add_order(Order::sell_limit(2, 0, 108, 10))?;
    engine.add_order(Order::buy_market(3, 0, 20).with_slippage(5))?;
    println!(
        "[5. 市价滑点保护] slippage=5 仅吃掉 100 档，108 档保留: {:?}",
        engine.order_book(0).unwrap().best_ask()
    );

    // 6. 止损单 & 追踪止损单
    let mut engine = reset_book();
    engine.add_order(Order::buy_limit(1, 0, 100, 20))?;
    engine.add_order(Order::sell_limit(2, 0, 200, 20))?;
    engine.add_order(Order::sell_market(3, 0, 10))?;
    engine.add_order(Order::buy_market(4, 0, 10))?;
    // 追踪卖止损限价单：距离 -10%（-1000 万分比），步长 -5%（-500 万分比）
    engine.add_order(Order::trailing_sell_stop_limit(
        5, 0, 0, 10, 10, -1000, -500,
    ))?;
    println!(
        "[6. 追踪止损初始] stop_price={} limit_price={}",
        engine.order(5).unwrap().stop_price,
        engine.order(5).unwrap().price
    );
    // 买一从 100 抬升至 120，追踪触发价随之上移至 108
    engine.modify_order(1, 120, 20)?;
    println!(
        "[6. 追踪止损上移后] stop_price={} limit_price={}",
        engine.order(5).unwrap().stop_price,
        engine.order(5).unwrap().price
    );

    Ok(())
}
