//! 示例 6：单线程吞吐量与延迟基准测试
//!
//! 对比测试高并发场景下纯限价挂撤单与混合撮合流（挂单 + 撮合 + 改单 + 撤单 + 报价）的单线程性能。
//! 务必使用 `--release` 运行以获得真实性能表现：
//! `cargo run --release --example 06_benchmark_throughput`

use std::time::Instant;

use matchbook::{MarketManager, Order, Quote, Symbol};

struct FastRng(u64);

impl FastRng {
    #[inline]
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    #[inline]
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + (self.next() % (hi - lo))
    }
}

fn setup_deep_book(engine: &mut MarketManager, depth: u64) -> u64 {
    let sym = Symbol::new(0, "BENCH");
    engine.add_symbol(sym).unwrap();
    engine.add_order_book(sym).unwrap();

    let mut id = 1u64;
    for i in 0..depth {
        engine
            .add_order(Order::buy_limit(id, 0, 9_900 - i, 100))
            .unwrap();
        id += 1;
        engine
            .add_order(Order::sell_limit(id, 0, 10_100 + i, 100))
            .unwrap();
        id += 1;
    }
    id
}

fn bench_insert_cancel() {
    const OPS: usize = 1_000_000;
    const PAIRS: usize = OPS / 2;

    let mut engine = MarketManager::new().with_matching(true);
    let start_id = setup_deep_book(&mut engine, 100);
    let mut rng = FastRng(0x1234_5678_9ABC_DEF0);

    let start = Instant::now();
    for id in start_id..start_id + PAIRS as u64 {
        let is_buy = rng.next() & 1 == 0;
        let price = if is_buy {
            rng.range(9_800, 9_950)
        } else {
            rng.range(10_050, 10_200)
        };
        let order = if is_buy {
            Order::buy_limit(id, 0, price, 10)
        } else {
            Order::sell_limit(id, 0, price, 10)
        };
        engine.add_order(order).unwrap();
        engine.delete_order(id).unwrap();
    }
    let elapsed = start.elapsed();
    let secs = elapsed.as_secs_f64();
    let ops_sec = OPS as f64 / secs;
    let ns_per_op = elapsed.as_nanos() as f64 / OPS as f64;

    println!(
        "[基准 1：限价挂单 + 撤单] 总操作={OPS} 耗时={secs:.3}s 吞吐={ops_sec:.0} ops/s 平均耗时={ns_per_op:.1} ns/op"
    );
}

fn bench_mixed_matching_workload() {
    const OPS: usize = 1_000_000;

    let mut engine = MarketManager::new().with_matching(true);
    let mut next_id = setup_deep_book(&mut engine, 50);
    let mut rng = FastRng(0xCAFE_BABE_DEAD_BEEF);

    let mut live_ids: Vec<u64> = (1..next_id).collect();
    let mut latencies_ns = Vec::with_capacity(OPS / 16 + 1);

    let total_start = Instant::now();
    for i in 0..OPS {
        let sample = i & 15 == 0;
        let op_start = if sample { Some(Instant::now()) } else { None };

        match rng.range(0, 100) {
            0..=54 => {
                // 55% 限价挂单或吃单（落在盘口中心附近，触发真实撮合与入簿）
                let id = next_id;
                next_id += 1;
                let is_buy = rng.next() & 1 == 0;
                let price = rng.range(9_970, 10_031);
                let qty = rng.range(1, 25);
                let order = if is_buy {
                    Order::buy_limit(id, 0, price, qty)
                } else {
                    Order::sell_limit(id, 0, price, qty)
                };
                engine.add_order(order).unwrap();
                if live_ids.len() < 8_000 && engine.order(id).is_some() {
                    live_ids.push(id);
                }
            }
            55..=69 => {
                // 15% 市价吃单
                let id = next_id;
                next_id += 1;
                let qty = rng.range(1, 15);
                let order = if rng.next() & 1 == 0 {
                    Order::buy_market(id, 0, qty)
                } else {
                    Order::sell_market(id, 0, qty)
                };
                engine.add_order(order).unwrap();
            }
            70..=89 if !live_ids.is_empty() => {
                // 20% 撤单
                let idx = (rng.next() as usize) % live_ids.len();
                let id = live_ids.swap_remove(idx);
                let _ = engine.delete_order(id);
            }
            90..=94 if !live_ids.is_empty() => {
                // 5% 改单
                let idx = (rng.next() as usize) % live_ids.len();
                let id = live_ids[idx];
                let _ = engine.modify_order(id, rng.range(9_970, 10_031), rng.range(1, 25));
            }
            _ => {
                // 5% 做市商双边报价补足盘口深度
                let qid = next_id;
                let bid_id = next_id + 1;
                let ask_id = next_id + 2;
                next_id += 3;
                let mid = rng.range(9_990, 10_011);
                let quote = Quote::new(qid, bid_id, ask_id, 0, mid - 20, mid + 20, 10, 10);
                engine.add_quote(quote).unwrap();
                if live_ids.len() < 8_000 {
                    if engine.order(bid_id).is_some() {
                        live_ids.push(bid_id);
                    }
                    if engine.order(ask_id).is_some() {
                        live_ids.push(ask_id);
                    }
                }
            }
        }

        if let Some(t0) = op_start {
            latencies_ns.push(t0.elapsed().as_nanos() as u64);
        }
    }
    let elapsed = total_start.elapsed();
    let secs = elapsed.as_secs_f64();
    let ops_sec = OPS as f64 / secs;
    let avg_ns = elapsed.as_nanos() as f64 / OPS as f64;

    latencies_ns.sort_unstable();
    let p50 = latencies_ns[latencies_ns.len() / 2];
    let p99 = latencies_ns[(latencies_ns.len() * 99) / 100];

    println!(
        "[基准 2：混合撮合负载] 总操作={OPS} 耗时={secs:.3}s 吞吐={ops_sec:.0} ops/s 平均={avg_ns:.1} ns/op P50(含计时)={p50} ns P99(含计时)={p99} ns (期末活跃挂单={})",
        engine.orders_count()
    );
}

fn main() {
    println!("=== matchbook 单线程性能基准测试 ===");
    bench_insert_cancel();
    bench_mixed_matching_workload();
}
