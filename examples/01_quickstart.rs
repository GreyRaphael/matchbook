//! 示例 1：快速入门（Quickstart）
//!
//! 展示从创建引擎、注册标的、建立订单簿、开启自动撮合到下单成交及查看盘口深度的完整最小流程。
//!
//! 运行方式：
//! `cargo run --example 01_quickstart`

use matchbook::{MarketManager, Order, Symbol};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. 创建撮合引擎（使用零开销默认空处理器）并开启自动撮合
    let mut engine = MarketManager::new().with_matching(true);

    // 2. 注册交易标的并创建对应的订单簿
    let btc = Symbol::new(0, "BTCUSDT");
    engine.add_symbol(btc)?;
    engine.add_order_book(btc)?;

    // 3. 放入多档买卖限价单构建盘口（价格单位可按业务定点数约定，例如 1 = 0.01 USDT）
    engine.add_order(Order::sell_limit(1, 0, 50_100, 15))?;
    engine.add_order(Order::sell_limit(2, 0, 50_200, 20))?;
    engine.add_order(Order::buy_limit(3, 0, 49_900, 10))?;
    engine.add_order(Order::buy_limit(4, 0, 49_800, 25))?;

    // 4. 提交一笔高于卖一价的买限价单，立即跨档吃单 18 手（吃空 50_100 的 15 手，再成交 50_200 的 3 手）
    engine.add_order(Order::buy_limit(5, 0, 50_200, 18))?;

    // 5. 查询盘口最优价与 5 档行情深度快照
    let book = engine.order_book(0).expect("订单簿已创建");
    println!("标的: {}", book.symbol());
    println!("当前买一: {:?}", book.best_bid());
    println!("当前卖一: {:?}", book.best_ask());
    println!("买卖价差: {:?}", book.spread());

    let (bids, asks) = book.depth(5);
    println!("\n--- 卖盘深度（由低到高）---");
    for lvl in asks.iter().rev() {
        println!(
            "  卖价={} 总量={} 笔数={}",
            lvl.price, lvl.total_volume, lvl.orders
        );
    }
    println!("--- 买盘深度（由高到低）---");
    for lvl in &bids {
        println!(
            "  买价={} 总量={} 笔数={}",
            lvl.price, lvl.total_volume, lvl.orders
        );
    }

    Ok(())
}
