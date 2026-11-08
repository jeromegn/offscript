//! Compact immutable entity metadata. Constant values are uncommon (and absent
//! from function entities), so keep them outside the 16-byte common entry.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default)]
pub(super) struct Index {
    entries: Vec<(u32, u32, u64)>,
    constants: Vec<(u32, i32)>,
    // General fallback for synthetic sequences with more than 2^32 entries.
    wide_constants: Vec<(usize, i32)>,
}
impl Index {
    pub(super) fn with_capacity(len: usize) -> Self {
        Self {
            entries: Vec::with_capacity(len),
            constants: Vec::new(),
            wide_constants: Vec::new(),
        }
    }
    pub(super) fn push(&mut self, (name, end, hash, constant): (u32, u32, u64, Option<i32>)) {
        if let Some(value) = constant {
            let at = self.entries.len();
            match u32::try_from(at) {
                Ok(at) => self.constants.push((at, value)),
                Err(_) => self.wide_constants.push((at, value)),
            }
        }
        self.entries.push((name, end, hash));
    }
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(super) fn bounds(&self, at: usize) -> (usize, usize, usize) {
        let start = at
            .checked_sub(1)
            .map_or(0, |previous| self.entries[previous].1 as usize);
        let (name, end, _) = self.entries[at];
        (start, name as usize, end as usize)
    }
    pub(super) fn value(&self, at: usize) -> (u64, Option<i32>) {
        let constant = match u32::try_from(at) {
            Ok(at) => self
                .constants
                .binary_search_by_key(&at, |&(index, _)| index)
                .ok()
                .map(|index| self.constants[index].1),
            Err(_) => self
                .wide_constants
                .binary_search_by_key(&at, |&(index, _)| index)
                .ok()
                .map(|index| self.wide_constants[index].1),
        };
        (self.entries[at].2, constant)
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, u32, u64, Option<i32>)> + '_ {
        let mut constants = self
            .constants
            .iter()
            .map(|&(at, value)| (at as usize, value))
            .chain(self.wide_constants.iter().copied())
            .peekable();
        self.entries
            .iter()
            .enumerate()
            .map(move |(at, &(name, end, hash))| {
                let constant = if constants.peek().is_some_and(|&(index, _)| index == at) {
                    Some(constants.next().unwrap().1)
                } else {
                    None
                };
                (name, end, hash, constant)
            })
    }
}
// Preserve the original sequence of four-tuples on disk. Decode directly to
// compact storage: no temporary Vec of the larger tuples or new cache format.
impl Serialize for Index {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}
impl<'de> Deserialize<'de> for Index {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Index;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a sequence of entity metadata")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Index, A::Error> {
                // Match serde's cautious preallocation limit for untrusted hints.
                let len = seq.size_hint().unwrap_or(0).min(1024 * 1024 / 16);
                let mut index = Index::with_capacity(len);
                while let Some(entry) = seq.next_element()? {
                    index.push(entry);
                }
                Ok(index)
            }
        }
        deserializer.deserialize_seq(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_entity_index_preserves_wire_bytes_and_constants() {
        let cases: [Vec<(u32, u32, u64, Option<i32>)>; 4] = [
            vec![],
            vec![(0, 0, 0, None)],
            vec![
                (2, 4, u64::MAX, None),
                (6, 8, 1, Some(i32::MIN)),
                (10, 12, 2, None),
                (14, 16, 3, Some(i32::MAX)),
                (18, 20, 4, Some(0)),
            ],
            (0..257).map(|i| (i, i, i as u64, Some(i as i32))).collect(),
        ];
        for entries in cases {
            let bytes = postcard::to_allocvec(&entries).unwrap();
            let index: Index = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(index.iter().collect::<Vec<_>>(), entries);
            assert_eq!(postcard::to_allocvec(&index).unwrap(), bytes);
            for (at, &(name, end, hash, constant)) in entries.iter().enumerate() {
                assert_eq!(
                    index.bounds(at),
                    (
                        if at == 0 {
                            0
                        } else {
                            entries[at - 1].1 as usize
                        },
                        name as usize,
                        end as usize
                    )
                );
                assert_eq!(index.value(at), (hash, constant));
            }
            let clone = index.clone();
            drop(index);
            assert_eq!(clone.iter().collect::<Vec<_>>(), entries);
        }
        assert_eq!(std::mem::size_of::<(u32, u32, u64)>(), 16);
    }
    #[test]
    fn compact_entities_preserve_lookup_order_and_clone_ownership() {
        use super::super::{Entities, Entity};
        let input: std::collections::BTreeMap<_, _> = (0..300)
            .map(|i| {
                (
                    format!("$name{i:03}é"),
                    Entity {
                        import: format!("(global $name{i:03}é i32)"),
                        hash: i as u64 * 7919,
                        constant: (i % 3 == 1).then_some(-i),
                    },
                )
            })
            .collect();
        let entities = Entities::new(input.clone()).unwrap();
        let restored: Entities =
            postcard::from_bytes(&postcard::to_allocvec(&entities).unwrap()).unwrap();
        let cloned = restored.clone();
        drop(restored);
        for entities in [&entities, &cloned] {
            assert_eq!(entities.len(), input.len());
            let ordered: Vec<_> = entities.iter().map(|entity| entity.name).collect();
            assert_eq!(
                ordered,
                input.keys().map(String::as_str).collect::<Vec<_>>()
            );
            for (name, expected) in &input {
                let entity = entities.get(name).unwrap();
                assert_eq!(
                    (entity.name, entity.import, entity.hash, entity.constant),
                    (
                        name.as_str(),
                        expected.import.as_str(),
                        expected.hash,
                        expected.constant
                    )
                );
            }
            for missing in ["", "$name001", "$name300é", "missing"] {
                assert!(entities.get(missing).is_none());
            }
        }
    }
}
