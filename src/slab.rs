//! 基于连续数组与空闲链表的定长对象池 `Slab<T>`。
//!
//! 用于替代堆指针分配订单与价格档位节点，将分配与释放严格控制在 O(1) 时间复杂度，
//! 并利用 `u32` 索引提高 CPU Cache 局部性。

use std::ops::{Index, IndexMut};

/// 表示无效槽位索引的哨兵值（等价于链表中的 `nullptr`）。
pub(crate) const NONE: u32 = u32::MAX;

#[derive(Debug, Clone)]
enum Slot<T> {
    Occupied(T),
    Vacant { next_free: u32 },
}

/// 连续内存定长对象池。
#[derive(Debug, Clone)]
pub(crate) struct Slab<T> {
    entries: Vec<Slot<T>>,
    free_head: u32,
    len: usize,
}

impl<T> Slab<T> {
    /// 创建一个带预设初始容量的对象池。
    #[inline]
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
            free_head: NONE,
            len: 0,
        }
    }

    /// 返回当前已占用的元素个数。
    #[cfg(test)]
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// 对象池是否为空。
    #[cfg(test)]
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// O(1) 插入对象并返回其槽位索引。
    #[inline]
    pub(crate) fn insert(&mut self, value: T) -> u32 {
        self.len += 1;
        if self.free_head != NONE {
            let idx = self.free_head;
            let next_free = match self.entries[idx as usize] {
                Slot::Vacant { next_free } => next_free,
                Slot::Occupied(_) => unreachable!("空闲链表头指向了已占用槽位"),
            };
            self.free_head = next_free;
            self.entries[idx as usize] = Slot::Occupied(value);
            idx
        } else {
            let idx = self.entries.len();
            assert!(idx < NONE as usize, "对象池索引超出 u32::MAX 上限");
            self.entries.push(Slot::Occupied(value));
            idx as u32
        }
    }

    /// O(1) 回收指定槽位并返回原对象。
    #[inline]
    pub(crate) fn remove(&mut self, idx: u32) -> T {
        let prev = std::mem::replace(
            &mut self.entries[idx as usize],
            Slot::Vacant {
                next_free: self.free_head,
            },
        );
        match prev {
            Slot::Occupied(val) => {
                self.free_head = idx;
                self.len -= 1;
                val
            }
            Slot::Vacant { .. } => panic!("试图重复释放空槽位 {idx}"),
        }
    }

    /// 按索引读取只读引用。
    #[cfg(test)]
    #[inline]
    pub(crate) fn get(&self, idx: u32) -> Option<&T> {
        match self.entries.get(idx as usize) {
            Some(Slot::Occupied(val)) => Some(val),
            _ => None,
        }
    }

    /// 按索引读取可变引用。
    #[cfg(test)]
    #[inline]
    pub(crate) fn get_mut(&mut self, idx: u32) -> Option<&mut T> {
        match self.entries.get_mut(idx as usize) {
            Some(Slot::Occupied(val)) => Some(val),
            _ => None,
        }
    }
}

impl<T> Index<u32> for Slab<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: u32) -> &Self::Output {
        match &self.entries[index as usize] {
            Slot::Occupied(val) => val,
            Slot::Vacant { .. } => panic!("访问了已释放的槽位 {index}"),
        }
    }
}

impl<T> IndexMut<u32> for Slab<T> {
    #[inline]
    fn index_mut(&mut self, index: u32) -> &mut Self::Output {
        match &mut self.entries[index as usize] {
            Slot::Occupied(val) => val,
            Slot::Vacant { .. } => panic!("访问了已释放的槽位 {index}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_remove_and_reuse_slots() {
        let mut slab = Slab::with_capacity(4);
        assert!(slab.is_empty());

        let i0 = slab.insert(10);
        let i1 = slab.insert(20);
        let i2 = slab.insert(30);
        assert_eq!(slab.len(), 3);
        assert_eq!(slab[i1], 20);

        assert_eq!(slab.remove(i1), 20);
        assert_eq!(slab.len(), 2);
        assert!(slab.get(i1).is_none());

        let i_reused = slab.insert(99);
        assert_eq!(i_reused, i1);
        if let Some(v) = slab.get_mut(i_reused) {
            *v = 199;
        }
        assert_eq!(slab[i_reused], 199);
        assert_eq!(slab.len(), 3);

        assert_eq!(slab.remove(i0), 10);
        assert_eq!(slab.remove(i2), 30);
        assert_eq!(slab.remove(i_reused), 199);
        assert!(slab.is_empty());
    }
}
