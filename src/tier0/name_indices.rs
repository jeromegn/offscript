//! Most small bodies need only a handful of symbolic names. Borrow their
//! spellings inline until a hash table amortizes its allocation and hashing.
use foldhash::{HashMap, HashMapExt};

const INLINE: usize = 8;

pub(super) enum NameIndices<'a> {
    Inline([Option<&'a str>; INLINE]),
    Map(HashMap<&'a str, u32>),
}

impl Default for NameIndices<'_> {
    fn default() -> Self { Self::Inline([None; INLINE]) }
}

impl<'a> NameIndices<'a> {
    pub(super) fn get(&self, name: &str) -> Option<u32> {
        match self {
            Self::Inline(names) => names.iter().position(|&key| key == Some(name)).map(|i| i as u32),
            Self::Map(names) => names.get(name).copied(),
        }
    }

    /// `next` is the body's next insertion-order index. Existing names keep
    /// their original index, including when the representation changes.
    pub(super) fn insert(&mut self, name: &'a str, next: u32) -> u32 {
        match self {
            Self::Inline(names) => {
                for (index, key) in names.iter_mut().enumerate() {
                    match key {
                        Some(key) if *key == name => return index as u32,
                        None => {
                            debug_assert_eq!(index as u32, next);
                            *key = Some(name);
                            return next;
                        }
                        _ => {}
                    }
                }
                let mut map = HashMap::with_capacity(INLINE + 1);
                map.extend(names.iter().enumerate().map(|(index, key)| (key.unwrap(), index as u32)));
                map.insert(name, next);
                *self = Self::Map(map);
                next
            }
            Self::Map(names) => *names.entry(name).or_insert(next),
        }
    }
}
