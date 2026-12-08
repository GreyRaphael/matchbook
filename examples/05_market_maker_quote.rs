//! 示例 5：做市商双边报价（`add_quote`）
//!
//! 展示做市商一次性提交买卖双边报价时的事件顺序（先触发 `on_add_quote`，再分别触发两次 `on_add_order`），
//! 以及当买价 >= 卖价或双腿 ID 冲突时如何整笔原子拒绝以防自成交。
//!
//! 运行方式：
//! `cargo run --example 05_market_maker_quote`

use matchcore::{ErrorCode, MarketHandler, MarketManager, Order, Quote, Symbol};

#[derive(Default)]
struct QuoteObserver {
    events: Vec<String>,
}

impl MarketHandler for QuoteObserver {
    fn on_add_quote(&mut self, quote: &Quote) {
        self.events.push(format!(
            "on_add_quote(id={}, bid={}@{}, ask={}@{})",
            quote.id, quote.bid_quantity, quote.bid_price, quote.ask_quantity, quote.ask_price
        ));
    }

    fn on_add_order(&mut self, order: &Order) {
        self.events.push(format!(
            "on_add_order(id={}, side={}, {}@{})",
            order.id, order.side, order.quantity, order.price
        ));
    }

    fn on_execute_order(&mut self, order: &Order, price: u64, quantity: u64) {
        self.events.push(format!(
            "on_execute_order(id={}, {}@{} qty={})",
            order.id, order.side, price, quantity
        ));
    }

    fn on_add_quote_failed(&mut self, quote: &Quote, error: ErrorCode) {
        self.events.push(format!(
            "on_add_quote_failed(id={}, error={})",
            quote.id, error
        ));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = MarketManager::with_handler(QuoteObserver::default()).with_matching(true);
    let sym = Symbol::new(0, "BTCUSDT");
    engine.add_symbol(sym)?;
    engine.add_order_book(sym)?;

    // 1. 合法双边报价：买 99_900(5) / 卖 100_100(8)
    let quote1 = Quote::new(1, 1001, 1002, 0, 99_900, 100_100, 5, 8);
    engine.add_quote(quote1)?;

    println!("--- 合法双边报价事件序列 ---");
    for ev in &engine.handler().events {
        println!("  {ev}");
    }

    // 2. 非法交叉报价（买价 100_200 >= 卖价 100_000）：原子拒绝，不发生自成交、不留单边单
    engine.handler_mut().events.clear();
    let bad_quote = Quote::new(2, 1003, 1004, 0, 100_200, 100_000, 5, 5);
    let err = engine.add_quote(bad_quote).unwrap_err();
    println!("\n--- 非法交叉报价被原子拒绝: {err} ---");
    for ev in &engine.handler().events {
        println!("  {ev}");
    }

    let book = engine.order_book(0).unwrap();
    println!(
        "\n当前盘口保持干净：买一={:?}，卖一={:?}",
        book.best_bid().map(|l| (l.price, l.total_volume)),
        book.best_ask().map(|l| (l.price, l.total_volume)),
    );
    Ok(())
}
