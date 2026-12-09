//! 示例 2：自定义事件回调处理器（MarketHandler）
//!
//! 展示如何通过实现 [`MarketHandler`] 订阅撮合成交、挂撤单、档位增量更新及失败通知。
//!
//! 运行方式：
//! `cargo run --example 02_custom_handler`

use matchbook::{
    ErrorCode, Level, MarketHandler, MarketManager, Order, OrderBook, OrderId, Symbol,
};

#[derive(Default)]
struct TradeLogger {
    trade_count: usize,
    total_executed_qty: u64,
}

impl MarketHandler for TradeLogger {
    fn on_add_symbol(&mut self, symbol: &Symbol) {
        println!("[标的注册] {symbol}");
    }

    fn on_add_level(&mut self, book: &OrderBook, level: &Level, top: bool) {
        println!(
            "[新增档位] {} {} price={} vol={} (top={})",
            book.symbol().name(),
            level.level_type,
            level.price,
            level.total_volume,
            top
        );
    }

    fn on_delete_level(&mut self, book: &OrderBook, level: &Level, top: bool) {
        println!(
            "[档位清空] {} {} price={} (top={})",
            book.symbol().name(),
            level.level_type,
            level.price,
            top
        );
    }

    fn on_add_order(&mut self, order: &Order) {
        println!(
            "[受理订单] id={} {} {} @ {} qty={}",
            order.id, order.side, order.order_type, order.price, order.quantity
        );
    }

    fn on_execute_order(&mut self, order: &Order, price: u64, quantity: u64) {
        self.trade_count += 1;
        self.total_executed_qty += quantity;
        println!(
            "[成交回报] order_id={} side={} 成交价={} 成交量={}",
            order.id, order.side, price, quantity
        );
    }

    fn on_delete_order(&mut self, order: &Order) {
        println!(
            "[订单结束] id={} 已成交={} 剩余撤单={}",
            order.id, order.executed_quantity, order.leaves_quantity
        );
    }

    fn on_add_order_failed(&mut self, order: &Order, error: ErrorCode) {
        println!("[下单拒绝] order_id={} 原因={}", order.id, error);
    }

    fn on_delete_order_failed(&mut self, id: OrderId, error: ErrorCode) {
        println!("[撤单拒绝] order_id={} 原因={}", id, error);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = MarketManager::with_handler(TradeLogger::default()).with_matching(true);
    let sym = Symbol::new(0, "ETHUSDT");
    engine.add_symbol(sym)?;
    engine.add_order_book(sym)?;

    engine.add_order(Order::sell_limit(101, 0, 3_000, 10))?;
    engine.add_order(Order::buy_limit(102, 0, 3_000, 6))?;

    // 演示触发失败回调：重复订单 ID 下单 & 撤销不存在的订单
    let _ = engine.add_order(Order::buy_limit(101, 0, 2_990, 5));
    let _ = engine.delete_order(999);

    println!(
        "\n统计：累计触发成交回调 {} 次，累计成交数量字段合计 {}。",
        engine.handler().trade_count,
        engine.handler().total_executed_qty
    );
    Ok(())
}
