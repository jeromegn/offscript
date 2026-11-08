//! Most small bodies need only a handful of symbolic names. Borrow their
//! spellings inline until a hash table amortizes its allocation and hashing.
use foldhash::{HashMap, HashMapExt};
use std::hash::BuildHasher;

/// A streamed body's names already own each spelling. Keep only their stable
/// insertion-order IDs here; collisions compare through that existing storage.
#[derive(Default)]
pub(super) struct OwnedIndices {
    ids: hashbrown::HashTable<u32>,
    hasher: foldhash::fast::RandomState,
}
impl OwnedIndices {
    fn get(&self, name: &str, names: &super::body_names::Names) -> Option<u32> {
        self.ids.find(self.hasher.hash_one(name), |&id| names.matches(id as usize, name)).copied()
    }
    pub(super) fn insert(&mut self, name: &str, next: u32, names: &super::body_names::Names) -> u32 {
        match self.ids.entry(self.hasher.hash_one(name), |&id| names.matches(id as usize, name),
            |&id| self.hasher.hash_one(&names[id as usize])) {
            hashbrown::hash_table::Entry::Occupied(entry) => *entry.get(),
            hashbrown::hash_table::Entry::Vacant(entry) => { entry.insert(next); next }
        }
    }
}


const INLINE: usize = 8;

pub(super) enum NameIndices<'a> {
    Owned(OwnedIndices),
    Inline([Option<&'a str>; INLINE]),
    Map(HashMap<&'a str, u32>),
    Stable { source: &'a str, names: HashMap<std::borrow::Cow<'a, str>, u32> },
}

impl Default for NameIndices<'_> {
    fn default() -> Self { Self::Inline([None; INLINE]) }
}

impl<'a> NameIndices<'a> {
    pub(super) fn stable(source: &'a str) -> Self { Self::Stable { source, names: HashMap::new() } }
    pub(super) fn get(&self, name: &str, body_names: &super::body_names::Names) -> Option<u32> {
        match self {
            Self::Owned(names) => names.get(name, body_names),
            Self::Inline(names) => names.iter().position(|&key| key == Some(name)).map(|i| i as u32),
            Self::Map(names) => names.get(name).copied(),
            Self::Stable { names, .. } => names.get(name).copied(),
        }
    }

    /// `next` is the body's next insertion-order index. Existing names keep
    /// their original index, including when the representation changes.
    pub(super) fn insert(&mut self, name: &'a str, next: u32, body_names: &super::body_names::Names) -> u32 {
        match self {
            Self::Owned(names) => names.insert(name, next, body_names),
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
            Self::Stable { source, names } => {
                // Most spellings already belong to the caller's source. Only
                // decoded or scratch-cloned strings need an owned fallback.
                let start = (name.as_ptr() as usize).wrapping_sub(source.as_ptr() as usize);
                if let Some(text) = start.checked_add(name.len()).and_then(|end| source.get(start..end)) {
                    *names.entry(std::borrow::Cow::Borrowed(text)).or_insert(next)
                } else if let Some(&index) = names.get(name) { index }
                else { names.insert(std::borrow::Cow::Owned(name.to_owned()), next); next }
            },
        }
    }
}
