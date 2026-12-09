//! 示例 4：订单全生命周期管理
//!
//! 演示 `reduce_order`（减量）、`modify_order`（改单）、`mitigate_order`（在途保护改单 IFM）、
//! `replace_order`（换单）及 `delete_order`（撤单）。
//!
//! 运行方式：
//! `cargo run --example 04_order_lifecycle`

use matchbook::{MarketManager, Order, Symbol};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = MarketManager::new().with_matching(true);
    let sym = Symbol::new(0, "AAPL");
    engine.add_symbol(sym)?;
    engine.add_order_book(sym)?;

    // 挂入初始买单（100手 @ 180）
    engine.add_order(Order::buy_limit(1, 0, 180, 100))?;
    println!("[初始挂单] {:?}", engine.order(1).unwrap());

    // 1. 主动减量 30 手（不丢失原有时间优先级）
    engine.reduce_order(1, 30)?;
    println!(
        "[减量 30] 剩余量={}（原总量={}）",
        engine.order(1).unwrap().leaves_quantity,
        engine.order(1).unwrap().quantity
    );

    // 2. 部分成交 20 手后，演示普通改单 vs In-Flight Mitigation
    engine.add_order(Order::sell_limit(2, 0, 180, 20))?;
    println!(
        "[部分成交 20] 已成交={} 剩余={}",
        engine.order(1).unwrap().executed_quantity,
        engine.order(1).unwrap().leaves_quantity
    );

    // 使用 mitigate_order 将目标总委托量调整为 60：
    // 由于此前已成交 20，新剩余量自动计算为 60 - 20 = 40，防止超额成交！
    engine.mitigate_order(1, 181, 60)?;
    println!(
        "[IFM 改单至总量 60] 新价格={} 新剩余量={}",
        engine.order(1).unwrap().price,
        engine.order(1).unwrap().leaves_quantity
    );

    // 3. 普通改单 modify_order（直接把剩余量重设为目标量 50）
    engine.modify_order(1, 182, 50)?;
    println!(
        "[普通改单至 50] 新价格={} 新剩余量={}",
        engine.order(1).unwrap().price,
        engine.order(1).unwrap().leaves_quantity
    );

    // 4. 换单 replace_order（用新订单 ID 10 替换旧订单 ID 1）
    engine.replace_order(1, 10, 183, 40)?;
    println!(
        "[换单 1 -> 10] 旧单存在={} 新单={:?}",
        engine.order(1).is_some(),
        engine.order(10).unwrap()
    );

    // 5. 撤单 delete_order
    engine.delete_order(10)?;
    println!("[撤单完成] 活跃挂单数={}", engine.orders_count());

    Ok(())
}
