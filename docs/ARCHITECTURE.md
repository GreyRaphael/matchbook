# matchbook 架构设计文档

本文档面向需要理解 `matchbook` 内部实现、复杂度特征及内存布局的团队开发者，解释在 **100% Safe Rust** 下如何实现比肩甚至超越 C++ 裸指针方案的单线程撮合性能。

---

## 1. 整体结构与数据流

```text
                       +--------------------------------------------+
                       |           MarketManager<H>                 |
                       |                                            |
  外部请求             |  handler: H (静态分发 MarketHandler)        |
  add_order / quote -->|                                            |
  modify / delete      |  symbols:     Vec<Option<Symbol>>          |  O(1) 下标定位
                       |  order_books: Vec<Option<OrderBook>>       |  O(1) 下标定位
                       |  orders:      FastHashMap<OrderId, u32>    |  O(1) 均摊查单
                       |  order_pool:  Slab<OrderNode>              |  O(1) 节点池
                       +---------------------+----------------------+
                                             |
                                             v (per SymbolId)
                       +--------------------------------------------+
                       |                OrderBook                   |
                       |                                            |
                       |  level_pool: Slab<LevelNode>               |  O(1) 档位池
                       |  best_bid / best_ask (+ 4 组止损最优缓存)   |  O(1) 撮合入口
                       |  bids / asks / buy_stop / sell_stop / ...  |  BTreeMap<Price, u32>
                       +---------------------+----------------------+
                                             |
                                             v (per LevelNode)
                       +--------------------------------------------+
                       |     同价位 FIFO 队列（u32 索引侵入双向链表） |
                       |                                            |
                       |  head -> [OrderNode] <-> [OrderNode] <- tail
                       |              |                             |
                       |              +--> level_idx (O(1) 反向定位) |
                       +--------------------------------------------+
```

---

## 2. 核心高性能数据结构设计

### 2.1 `Slab<T>` + `u32` 索引替代裸指针

在 C++（如 CppTrader）中，订单节点与价格档位通常通过裸指针相互引用（`OrderNode` 内嵌 `prev/next` 指针及 `LevelNode*` 反向指针）。在 Rust 中若直接用 `Rc<RefCell<...>>` 或标准库 `LinkedList` 会带来引用计数、动态借用检查与大量堆分配开销。

`matchbook` 采用 **连续数组对象池 `Slab<T>` + `u32` 槽位索引**：
- **零热路径堆分配**：空槽位在原数组内以侵入式 `free_head: u32` 单链表串起，分配与回收严格 **O(1)**，无需通用内存分配器做空闲块合并（优于 CppTrader 的 first-fit 页式分配器）。
- **更高的 Cache 密度**：`prev: u32`、`next: u32`、`level_idx: u32` 合计仅占 **12 字节**（相比 64 位下三个裸指针的 24 字节减半），相邻节点紧密排列在同一块连续内存中。
- **100% Safe Rust**：全局开启 `#![forbid(unsafe_code)]`，没有悬垂指针或释放后使用风险。

### 2.2 索引式侵入双向链表（O(1) 撤单 / 减量）

每个 `LevelNode` 维护队头 `head: u32` 与队尾 `tail: u32`，每个 `OrderNode` 内嵌 `prev: u32`、`next: u32` 与所属档位索引 `level_idx: u32`。

撤单或减量时的完整路径严格为 **O(1)**：
1. `orders.get(&order_id)` 命中 `order_idx`；
2. 读取 `order_pool[order_idx].level_idx` 直达所属 `LevelNode`（**完全绕开 `BTreeMap` 查找**）；
3. 直接修改前后邻接节点的 `prev` / `next` 完成摘链，并同步扣减档位的 `total_volume`、`hidden_volume`、`visible_volume` 与 `orders`；
4. 仅当该价位剩余总量为 `0` 时，才从 `BTreeMap` 删除该空档位并回收 `LevelNode`。

### 2.3 `BTreeMap<Price, u32>` + 最优档位缓存

每个 `OrderBook` 内聚维护 6 组 `BTreeMap<Price, u32>`（限价买卖、止损买卖、追踪止损买卖）及各自的 `level_pool: Slab<LevelNode>`：
- **现代 CPU 友好**：`BTreeMap` 每个 B-Tree 节点连续存放多组 Key（约 11 个价位），树高远低于红黑树或 AVL 树，更契合 CPU L1/L2 缓存行预取。
- **Top-of-Book 缓存**：`OrderBook` 缓存 `best_bid`、`best_ask` 等 6 个最优 `(Price, level_idx)`。撮合主循环读取买一/卖一价位严格为 **O(1)**，仅当最优价被彻底打穿或插入更优价格时更新缓存。
- **内聚 `level_pool` 设计**：`OrderBook` 自身持有 `level_pool`，使得回调参数 `&OrderBook` 可以直接向外部提供 `book.best_bid()`、`book.bids()`、`book.depth(n)` 等零拷贝只读视图。

### 2.4 SwissTable + Murmur3 `fmix64`（`FastHasher`）

Rust 标准库 `HashMap` 底层采用基于 SIMD 并行探测的 `hashbrown`（Google SwissTable），但其默认哈希器 SipHash 1-3 面向抗碰撞而非极致整型性能。
`matchbook` 针对连续递增的 `u64` 订单 ID 实现了与 CppTrader `FastHash` 等价的 MurmurHash3 `fmix64` 混合器，并预设 `16,384` 初始桶容量，兼顾极低哈希计算成本与无墓碑高性能删除。

### 2.5 泛型静态分发 `MarketHandler`

`MarketManager<H: MarketHandler = DefaultHandler>` 将事件回调实现作为编译期泛型参数：
- 使用默认的零大小类型 `DefaultHandler` 时，所有回调方法为空内联函数，编译器直接消除全部回调分支；
- 使用自定义处理器时，回调逻辑直接单态化并允许跨边界内联，无虚函数表间接跳转惩罚。

### 2.6 无借用冲突的状态拆分

内部将 `MarketManager<H>` 拆分为 `handler: H` 与 `state: EngineState` 两个正交字段，使得撮合主循环在修改 `state.order_books` 和 `state.order_pool` 的同时能够自由借用 `&mut handler` 发送增量事件，兼顾代码可读性与零运行时开销。

---

## 3. 核心操作时间复杂度汇总

| 操作 | 核心路径 | 时间复杂度 |
| :--- | :--- | :--- |
| 查询标的 / 订单簿 | `Vec::get(symbol_id as usize)` | **O(1)** |
| 查询在簿订单 | `FastHashMap<OrderId, u32>` | **O(1)** 均摊 |
| 限价挂单（已有档位） | `BTreeMap::get` + 链表尾插 + 哈希写入 | **O(log P)** |
| 限价挂单（新增档位） | `BTreeMap::insert` + 节点池插入 | **O(log P)** |
| 撤单 / 减量（档位未清空） | 哈希查单 → `level_idx` 摘链 | **O(1)** |
| 撤单 / 减量（清空整档位） | 摘链 + `BTreeMap::remove` | **O(log P)** |
| 最优价持续撮合 | 最优缓存直取队列头成交 | 单笔成交 **O(1)**（吃空整档位时 **O(log P)**） |
| 改单 / 换单 | 摘除旧单 + 重新入簿 / 撮合 | **O(1) ~ O(log P)** |

> 注：$P$ 为当前订单簿中活跃价格档位数量。
