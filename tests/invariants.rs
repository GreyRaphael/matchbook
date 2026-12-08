//! 高频随机混合操作流下的订单簿不变量校验测试。

use matchcore::{MarketManager, Order, Quote, Symbol, TimeInForce};

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, lo: u64, hi_excl: u64) -> u64 {
        lo + (self.next_u64() % (hi_excl - lo))
    }
}

fn verify_invariants(market: &MarketManager, live_ids: &[u64]) {
    let book = market.order_book(0).expect("订单簿必须存在");

    // 1. 最优买价严格小于最优卖价（自动撮合开启且无 AON 阻挡时必成立）
    if let (Some(bid), Some(ask)) = (book.best_bid(), book.best_ask()) {
        assert!(
            bid.price < ask.price,
            "出现交叉盘口: best_bid={}, best_ask={}",
            bid.price,
            ask.price
        );
    }

    // 2. 档位单调有序且内部数量守恒
    let mut prev_bid_price = u64::MAX;
    let mut book_bid_vol = 0u64;
    let mut book_bid_orders = 0usize;
    for lvl in book.bids() {
        assert!(lvl.price < prev_bid_price);
        assert!(lvl.orders > 0);
        assert!(lvl.total_volume > 0);
        assert_eq!(lvl.total_volume, lvl.visible_volume + lvl.hidden_volume);
        prev_bid_price = lvl.price;
        book_bid_vol += lvl.total_volume;
        book_bid_orders += lvl.orders;
    }

    let mut prev_ask_price = 0u64;
    let mut book_ask_vol = 0u64;
    let mut book_ask_orders = 0usize;
    for lvl in book.asks() {
        assert!(lvl.price > prev_ask_price);
        assert!(lvl.orders > 0);
        assert!(lvl.total_volume > 0);
        assert_eq!(lvl.total_volume, lvl.visible_volume + lvl.hidden_volume);
        prev_ask_price = lvl.price;
        book_ask_vol += lvl.total_volume;
        book_ask_orders += lvl.orders;
    }

    // 3. 最优档位缓存与迭代器首项一致
    assert_eq!(book.best_bid().copied(), book.bids().next().copied());
    assert_eq!(book.best_ask().copied(), book.asks().next().copied());

    // 4. 订单池统计量与订单簿聚合量严格吻合
    let mut pool_bid_vol = 0u64;
    let mut pool_ask_vol = 0u64;
    let mut pool_count = 0usize;
    for &id in live_ids {
        if let Some(o) = market.order(id) {
            pool_count += 1;
            assert!(o.leaves_quantity > 0);
            assert!(o.leaves_quantity <= o.quantity);
            if o.is_buy() {
                pool_bid_vol += o.leaves_quantity;
            } else {
                pool_ask_vol += o.leaves_quantity;
            }
        }
    }

    assert_eq!(pool_count, market.orders_count());
    assert_eq!(pool_count, book_bid_orders + book_ask_orders);
    assert_eq!(pool_bid_vol, book_bid_vol);
    assert_eq!(pool_ask_vol, book_ask_vol);
}

#[test]
fn randomized_order_flow_preserves_all_book_invariants() {
    let mut market = MarketManager::new().with_matching(true);
    let sym = Symbol::new(0, "STRESS");
    market.add_symbol(sym).unwrap();
    market.add_order_book(sym).unwrap();

    let mut rng = Rng(0xDEAD_BEEF_CAFE_BABEu64);
    let mut next_id = 1u64;
    let mut candidate_ids: Vec<u64> = Vec::with_capacity(4096);

    for step in 0..20_000 {
        let action = rng.range(0, 100);
        if action < 45 {
            // 限价买/卖（含普通、IOC、FOK 与冰山单）
            let id = next_id;
            next_id += 1;
            let is_buy = rng.range(0, 2) == 0;
            let price = rng.range(90, 111);
            let qty = rng.range(1, 50);
            let tif = match rng.range(0, 10) {
                0 => TimeInForce::Ioc,
                1 => TimeInForce::Fok,
                _ => TimeInForce::Gtc,
            };
            let mut order = if is_buy {
                Order::buy_limit(id, 0, price, qty)
            } else {
                Order::sell_limit(id, 0, price, qty)
            }
            .with_tif(tif);
            if tif == TimeInForce::Gtc && rng.range(0, 5) == 0 {
                order = order.with_max_visible_quantity(rng.range(0, 10));
            }
            market.add_order(order).unwrap();
            if market.order(id).is_some() {
                candidate_ids.push(id);
            }
        } else if action < 55 {
            // 市价买/卖（带可选滑点）
            let id = next_id;
            next_id += 1;
            let qty = rng.range(1, 30);
            let mut order = if rng.range(0, 2) == 0 {
                Order::buy_market(id, 0, qty)
            } else {
                Order::sell_market(id, 0, qty)
            };
            if rng.range(0, 2) == 0 {
                order = order.with_slippage(rng.range(0, 5));
            }
            market.add_order(order).unwrap();
        } else if action < 68 && !candidate_ids.is_empty() {
            // 减量
            let pos = rng.range(0, candidate_ids.len() as u64) as usize;
            let id = candidate_ids[pos];
            let qty = rng.range(1, 20);
            let _ = market.reduce_order(id, qty);
        } else if action < 78 && !candidate_ids.is_empty() {
            // 改价改量（普通 modify 或 mitigate）
            let pos = rng.range(0, candidate_ids.len() as u64) as usize;
            let id = candidate_ids[pos];
            let new_price = rng.range(90, 111);
            let new_qty = rng.range(1, 50);
            if rng.range(0, 2) == 0 {
                let _ = market.modify_order(id, new_price, new_qty);
            } else {
                let _ = market.mitigate_order(id, new_price, new_qty);
            }
        } else if action < 88 && !candidate_ids.is_empty() {
            // 换单
            let pos = rng.range(0, candidate_ids.len() as u64) as usize;
            let old_id = candidate_ids[pos];
            if market.order(old_id).is_some() {
                let new_id = next_id;
                next_id += 1;
                let new_price = rng.range(90, 111);
                let new_qty = rng.range(1, 50);
                market
                    .replace_order(old_id, new_id, new_price, new_qty)
                    .unwrap();
                if market.order(new_id).is_some() {
                    candidate_ids[pos] = new_id;
                }
            }
        } else if action < 95 && !candidate_ids.is_empty() {
            // 撤单
            let pos = rng.range(0, candidate_ids.len() as u64) as usize;
            let id = candidate_ids.swap_remove(pos);
            let _ = market.delete_order(id);
        } else {
            // 做市商双边报价
            let qid = next_id;
            let bid_id = next_id + 1;
            let ask_id = next_id + 2;
            next_id += 3;
            let mid = rng.range(95, 106);
            let quote = Quote::new(
                qid,
                bid_id,
                ask_id,
                0,
                mid - rng.range(1, 4),
                mid + rng.range(1, 4),
                rng.range(1, 25),
                rng.range(1, 25),
            );
            market.add_quote(quote).unwrap();
            if market.order(bid_id).is_some() {
                candidate_ids.push(bid_id);
            }
            if market.order(ask_id).is_some() {
                candidate_ids.push(ask_id);
            }
        }

        // 定期压缩清理已平仓 ID，避免扫描表无限膨胀
        if step % 200 == 199 {
            candidate_ids.retain(|&id| market.order(id).is_some());
            verify_invariants(&market, &candidate_ids);
        }
    }

    candidate_ids.retain(|&id| market.order(id).is_some());
    verify_invariants(&market, &candidate_ids);

    // 全部撤单后验证零残留
    for id in candidate_ids {
        market.delete_order(id).unwrap();
    }
    assert_eq!(market.orders_count(), 0);
    assert!(market.order_book(0).unwrap().is_empty());
}
