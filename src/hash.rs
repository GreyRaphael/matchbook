//! 面向整型订单编号的高速无加密哈希实现。
//!
//! 搭配标准库底层基于 SIMD 的 SwissTable `HashMap`，替代较重的默认 SipHash 1-3，
//! 使用 MurmurHash3 `fmix64` 混合函数充分打散连续递增的 `OrderId`。

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// MurmurHash3 `fmix64` 轻量级整型哈希器。
#[derive(Default)]
pub(crate) struct FastHasher {
    state: u64,
}

#[inline]
const fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    k ^= k >> 33;
    k = k.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    k ^= k >> 33;
    k
}

impl Hasher for FastHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state = self.state.rotate_left(8) ^ (b as u64);
        }
        self.state = fmix64(self.state);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        // 单 u64 键初始 state=0 时等价于 fmix64(i) 零额外开销；复合键时保留前序状态避免覆写碰撞
        self.state = fmix64(self.state ^ i);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.state
    }
}

/// 使用 [`FastHasher`] 的高速哈希映射。
pub(crate) type FastHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

#[cfg(test)]
mod tests {
    use super::{FastHashMap, FastHasher, fmix64};
    use std::hash::Hasher;

    #[test]
    fn fast_hashmap_basic_ops() {
        let mut map = FastHashMap::with_capacity_and_hasher(64, Default::default());
        for id in 1..=100u64 {
            assert!(map.insert(id, id * 10).is_none());
        }
        assert_eq!(map.get(&42), Some(&420));
        assert_eq!(map.remove(&42), Some(420));
        assert_eq!(map.get(&42), None);
    }

    #[test]
    fn fast_hasher_preserves_single_u64_and_mixes_composite_keys() {
        let mut h_single = FastHasher::default();
        h_single.write_u64(12345);
        assert_eq!(h_single.finish(), fmix64(12345));

        let mut h_ab = FastHasher::default();
        h_ab.write_u64(1);
        h_ab.write_u64(2);

        let mut h_cb = FastHasher::default();
        h_cb.write_u64(999);
        h_cb.write_u64(2);

        let mut h_ba = FastHasher::default();
        h_ba.write_u64(2);
        h_ba.write_u64(1);

        assert_ne!(h_ab.finish(), h_cb.finish());
        assert_ne!(h_ab.finish(), h_ba.finish());
    }
}
