//! An append-only list whose copies share storage.
//!
//! The writer extends its copy of a segment's directory while published snapshots keep reading theirs. Copying the
//! list costs one reference count, whatever its length, and an element never moves once it is stored, so publishing
//! after every append stays constant time. A plain `Vec` behind an `Arc` is copied in full by the first append after
//! each publication, which makes a segment of many small blocks quadratic.

use std::{
    ops::Index,
    sync::{Arc, OnceLock},
};

const FIRST: usize = 8;
const FIRST_LOG2: u32 = FIRST.ilog2();
/// Chunks double in size: 8, 16, 32, …
const CHUNKS: usize = 40;

type Chunk<T> = Box<[OnceLock<T>]>;

struct Storage<T> {
    chunks: [OnceLock<Chunk<T>>; CHUNKS],
}

pub struct Log<T> {
    /// `None` until the first element.
    storage: Option<Arc<Storage<T>>>,
    len: usize,
}

impl<T> Default for Log<T> {
    fn default() -> Self {
        Self {
            storage: None,
            len: 0,
        }
    }
}

impl<T> Clone for Log<T> {
    fn clone(&self) -> Self {
        Self {
            storage: self.storage.clone(),
            len: self.len,
        }
    }
}

fn locate(index: usize) -> (usize, usize) {
    let position = index + FIRST;
    let chunk = position.ilog2() - FIRST_LOG2;
    (chunk as usize, position - (FIRST << chunk))
}

impl<T> Log<T> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        if index >= self.len {
            return None;
        }
        let (chunk, offset) = locate(index);
        self.storage.as_ref()?.chunks[chunk].get()?[offset].get()
    }

    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = &T> + ExactSizeIterator + Clone + use<'_, T> {
        (0..self.len).map(|index| &self[index])
    }
}

impl<T: Clone> Log<T> {
    /// Forgets the elements from `len` on. Copies that have them keep them; the next push gives this copy storage of
    /// its own.
    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    pub fn push(&mut self, value: T) {
        let storage = self.storage.get_or_insert_with(|| {
            Arc::new(Storage {
                chunks: [const { OnceLock::new() }; CHUNKS],
            })
        });
        let (chunk, offset) = locate(self.len);
        let slots = storage.chunks[chunk]
            .get_or_init(|| (0..FIRST << chunk).map(|_| OnceLock::new()).collect());
        if let Err(value) = slots[offset].set(value) {
            // Another copy was extended past this point: continue on storage of our own.
            let mut own: Self = self.iter().cloned().collect();
            own.push(value);
            *self = own;
            return;
        }
        self.len += 1;
    }
}

impl<T: Clone> FromIterator<T> for Log<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut log = Self::default();
        for value in values {
            log.push(value);
        }
        log
    }
}

impl<T> Index<usize> for Log<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        self.get(index).expect("log index in range")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_truncated_log_grows_again_without_touching_copies() {
        let mut log: Log<u32> = (0..100).collect();
        let copy = log.clone();
        log.truncate(40);
        assert!(log.get(40).is_none());
        for value in 1000..1100 {
            log.push(value);
        }
        assert!(log.iter().copied().eq((0..40).chain(1000..1100)));
        assert!(copy.iter().copied().eq(0..100));
        log.truncate(500);
        assert_eq!(log.len(), 140);
    }

    #[test]
    fn copies_keep_their_length_while_the_original_grows() {
        let mut log = Log::default();
        let mut copies = Vec::new();
        for value in 0..10_000u32 {
            if value % 97 == 0 {
                copies.push(log.clone());
            }
            log.push(value);
        }
        assert!(log.iter().copied().eq(0..10_000));
        assert!(log.iter().rev().copied().eq((0..10_000).rev()));
        for (i, copy) in copies.iter().enumerate() {
            assert_eq!(copy.len(), i * 97);
            assert!(copy.iter().copied().eq(0..copy.len() as u32));
            assert!(copy.get(copy.len()).is_none());
        }
    }

    #[test]
    fn a_copy_extended_after_the_original_does_not_see_or_change_its_elements() {
        let mut original: Log<u32> = (0..20).collect();
        let mut copy = original.clone();
        original.push(20);
        copy.push(99);
        copy.push(100);
        assert!(original.iter().copied().eq(0..21));
        assert!(copy.iter().copied().eq((0..20).chain([99, 100])));
    }

    #[test]
    fn readers_on_other_threads_see_complete_elements() {
        let mut log = Log::default();
        std::thread::scope(|scope| {
            for value in 0..2_000usize {
                log.push(vec![value; 3]);
                if value % 100 == 0 {
                    let copy = log.clone();
                    scope.spawn(move || {
                        for (i, element) in copy.iter().enumerate() {
                            assert_eq!(element, &vec![i; 3]);
                        }
                    });
                }
            }
        });
    }
}
