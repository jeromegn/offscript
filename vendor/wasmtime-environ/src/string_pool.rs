//! Simple string interning.

use crate::{error::OutOfMemory, prelude::*};
use core::{fmt, hash::BuildHasher, num::NonZeroU32};

/// An interned string associated with a particular string in a `StringPool`.
///
/// Allows for $O(1)$ equality tests, $O(1)$ hashing, and $O(1)$
/// arbitrary-but-stable ordering.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Atom {
    index: NonZeroU32,
}

/// A pool of interned strings.
///
/// Insert new strings with [`StringPool::insert`] to get an `Atom` that is
/// unique per string within the context of the associated pool.
///
/// Once you have interned a string into the pool and have its `Atom`, you can
/// get the interned string slice via `&pool[atom]` or `pool.get(atom)`.
///
/// In general, there are no correctness protections against indexing into a
/// different `StringPool` from the one that the `Atom` was not allocated
/// inside. Doing so is memory safe but may panic or otherwise return incorrect
/// results.
#[derive(Default)]
pub struct StringPool {
    /// The table stores only four-byte Atoms; string equality reads owned
    /// storage. No borrowed keys or lifetime-dependent destruction is needed.
    index: hashbrown::HashTable<Atom>,
    hasher: hashbrown::DefaultHashBuilder,

    /// Deserialized names share one immutable allocation in Atom order.
    packed: Option<PackedStrings>,
    /// Names inserted later retain independent immutable storage.
    strings: TryVec<Box<str>>,
}

struct PackedStrings {
    text: Box<str>,
    ends: TryVec<usize>,
}

impl PackedStrings {
    fn get(&self, index: usize) -> &str {
        let start = index
            .checked_sub(1)
            .map_or(0, |previous| self.ends[previous]);
        &self.text[start..self.ends[index]]
    }
}

impl fmt::Debug for StringPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Strings<'a>(&'a StringPool);
        impl fmt::Debug for Strings<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_map()
                    .entries(
                        self.0
                            .all_strings()
                            .enumerate()
                            .map(|(i, s)| (Atom::new(i), s)),
                    )
                    .finish()
            }
        }

        f.debug_struct("StringPool")
            .field("strings", &Strings(self))
            .finish()
    }
}

impl TryClone for StringPool {
    fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let mut new_pool = StringPool::new();
        if let Some(packed) = &self.packed {
            new_pool.packed = Some(PackedStrings {
                text: packed.text.try_clone()?,
                ends: packed.ends.try_clone()?,
            });
        }
        new_pool.strings = self.strings.try_clone()?;
        // Atoms address the clone's storage, so rebuilding needs no payload
        // copies beyond the independent storage above.
        new_pool.reserve_index(self.len())?;
        for i in 0..new_pool.len() {
            let atom = Atom::new(i);
            let hash = new_pool.hasher.hash_one(&new_pool[atom]);
            new_pool
                .index
                .insert_unique(hash, atom, |_| unreachable!("reserved capacity"));
        }
        Ok(new_pool)
    }
}

impl TryClone for Atom {
    fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(*self)
    }
}

impl core::ops::Index<Atom> for StringPool {
    type Output = str;

    #[inline]
    #[track_caller]
    fn index(&self, atom: Atom) -> &Self::Output {
        self.get(atom).unwrap()
    }
}

// For convenience, to avoid `*atom` noise at call sites.
impl core::ops::Index<&'_ Atom> for StringPool {
    type Output = str;

    #[inline]
    #[track_caller]
    fn index(&self, atom: &Atom) -> &Self::Output {
        self.get(*atom).unwrap()
    }
}

impl serde::ser::Serialize for StringPool {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.len()))?;
        for s in self.all_strings() {
            seq.serialize_element(s)?;
        }
        seq.end()
    }
}

impl<'de> serde::de::Deserialize<'de> for StringPool {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = StringPool;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a `StringPool` sequence of strings")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                use serde::de::Error as _;

                let mut pool = StringPool::new();

                // Decode directly into contiguous storage. `visit_str` also
                // handles non-borrowing formats, so no input lifetime escapes.
                struct Append<'a>(&'a mut TryString);
                impl<'de> serde::de::Visitor<'de> for Append<'_> {
                    type Value = ();
                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("an interned string")
                    }
                    fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<(), E> {
                        self.0.push_str(s).map_err(E::custom)
                    }
                }
                impl<'de> serde::de::DeserializeSeed<'de> for Append<'_> {
                    type Value = ();
                    fn deserialize<D: serde::Deserializer<'de>>(
                        self,
                        d: D,
                    ) -> Result<(), D::Error> {
                        d.deserialize_str(self)
                    }
                }
                let mut text = TryString::new();
                let mut ends = TryVec::new();
                if let Some(len) = seq.size_hint() {
                    ends.reserve(len).map_err(A::Error::custom)?;
                }
                while let Some(()) = seq.next_element_seed(Append(&mut text))? {
                    ends.push(text.len()).map_err(A::Error::custom)?;
                }
                pool.packed = Some(PackedStrings {
                    text: text.into_boxed_str().map_err(A::Error::custom)?,
                    ends,
                });
                pool.reserve_index(pool.len()).map_err(A::Error::custom)?;
                for i in 0..pool.len() {
                    let atom = Atom::new(i);
                    let hash = pool.hasher.hash_one(&pool[atom]);
                    if pool.find(hash, &pool[atom]).is_some() {
                        // Arbitrary sequences retain first-occurrence interning.
                        // The fallback's capacity follows unique names, not the
                        // input count, and discards duplicate packed bytes.
                        let mut unique = StringPool::new();
                        for s in pool.all_strings() {
                            unique.insert(s).map_err(A::Error::custom)?;
                        }
                        return Ok(unique);
                    }
                    pool.index
                        .insert_unique(hash, atom, |_| unreachable!("reserved capacity"));
                }

                Ok(pool)
            }
        }
        deserializer.deserialize_seq(Visitor)
    }
}

impl StringPool {
    /// Create a new, empty pool.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a new string into this pool.
    pub fn insert(&mut self, s: &str) -> Result<Atom, OutOfMemory> {
        let hash = self.hasher.hash_one(s);
        if let Some(atom) = self.find(hash, s) {
            return Ok(atom);
        }
        self.reserve_index(1)?;
        self.strings.reserve(1)?;

        let mut owned = TryString::new();
        owned.reserve_exact(s.len())?;
        owned.push_str(s).expect("reserved capacity");
        let owned = owned
            .into_boxed_str()
            .expect("reserved exact capacity, so shouldn't need to realloc");

        self.insert_new_boxed_str(owned, hash)
    }

    fn insert_new_boxed_str(&mut self, owned: Box<str>, hash: u64) -> Result<Atom, OutOfMemory> {
        debug_assert!(self.get_atom(&owned).is_none());
        let atom = Atom::new(self.len());
        self.strings.push(owned)?;
        self.index
            .insert_unique(hash, atom, |_| unreachable!("reserved capacity"));
        Ok(atom)
    }

    fn reserve_index(&mut self, additional: usize) -> Result<(), OutOfMemory> {
        let hasher = &self.hasher;
        let packed = &self.packed;
        let packed_len = self.packed_len();
        let strings = &self.strings;
        self.index
            .try_reserve(additional, |atom| {
                let i = atom.index();
                let text = if i < packed_len {
                    packed.as_ref().unwrap().get(i)
                } else {
                    &strings[i - packed_len]
                };
                hasher.hash_one(text)
            })
            .map_err(|_| {
                OutOfMemory::new(
                    self.len()
                        .saturating_add(additional)
                        .saturating_mul(core::mem::size_of::<Atom>()),
                )
            })
    }

    /// Get the `Atom` for the given string, if it has already been inserted
    /// into this pool.
    pub fn get_atom(&self, s: &str) -> Option<Atom> {
        self.find(self.hasher.hash_one(s), s)
    }

    fn find(&self, hash: u64, s: &str) -> Option<Atom> {
        self.index.find(hash, |atom| &self[*atom] == s).copied()
    }

    /// Does this pool contain the given `atom`?
    #[inline]
    pub fn contains(&self, atom: Atom) -> bool {
        atom.index() < self.len()
    }

    /// Get the string associated with the given `atom`, if the pool contains
    /// the atom.
    #[inline]
    pub fn get(&self, atom: Atom) -> Option<&str> {
        let index = atom.index();
        let packed_len = self.packed_len();
        if index < packed_len {
            Some(self.packed.as_ref().unwrap().get(index))
        } else {
            self.strings.get(index - packed_len).map(|s| &**s)
        }
    }

    /// Get the number of strings in this pool.
    pub fn len(&self) -> usize {
        self.packed_len() + self.strings.len()
    }

    fn packed_len(&self) -> usize {
        self.packed.as_ref().map_or(0, |packed| packed.ends.len())
    }

    fn all_strings(&self) -> impl Iterator<Item = &str> {
        (0..self.packed_len())
            .map(|index| self.packed.as_ref().unwrap().get(index))
            .chain(self.strings.iter().map(|s| &**s))
    }
}

impl Default for Atom {
    #[inline]
    fn default() -> Self {
        Self {
            index: NonZeroU32::MAX,
        }
    }
}

impl fmt::Debug for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Atom")
            .field("index", &self.index())
            .finish()
    }
}

// Allow using `Atom` in `SecondaryMap`s.
impl crate::EntityRef for Atom {
    fn new(index: usize) -> Self {
        Atom::new(index)
    }

    fn index(self) -> usize {
        Atom::index(&self)
    }
}

impl serde::ser::Serialize for Atom {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serde::ser::Serialize::serialize(&self.index, serializer)
    }
}

impl<'de> serde::de::Deserialize<'de> for Atom {
    fn deserialize<D>(deserializer: D) -> core::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let index = serde::de::Deserialize::deserialize(deserializer)?;
        Ok(Self { index })
    }
}

impl Atom {
    fn new(index: usize) -> Self {
        assert!(index < usize::try_from(u32::MAX).unwrap());
        let index = u32::try_from(index).unwrap();
        let index = NonZeroU32::new(index + 1).unwrap();
        Self { index }
    }

    /// Get this atom's index in its pool.
    pub fn index(&self) -> usize {
        let index = self.index.get() - 1;
        usize::try_from(index).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic() -> Result<()> {
        let mut pool = StringPool::new();

        let a = pool.insert("a")?;
        assert_eq!(&pool[a], "a");
        assert_eq!(pool.get_atom("a"), Some(a));

        let a2 = pool.insert("a")?;
        assert_eq!(a, a2);
        assert_eq!(&pool[a2], "a");

        let b = pool.insert("b")?;
        assert_eq!(&pool[b], "b");
        assert_ne!(a, b);
        assert_eq!(pool.get_atom("b"), Some(b));

        assert!(pool.get_atom("zzz").is_none());

        let mut pool2 = StringPool::new();
        let c = pool2.insert("c")?;
        assert_eq!(&pool2[c], "c");
        assert_eq!(a, c);
        assert_eq!(&pool2[a], "c");
        assert!(!pool2.contains(b));
        assert!(pool2.get(b).is_none());

        Ok(())
    }

    #[test]
    fn stress() -> Result<()> {
        let mut pool = StringPool::new();

        let n = if cfg!(miri) { 100 } else { 10_000 };

        for _ in 0..2 {
            let atoms: TryVec<_> = (0..n).map(|i| pool.insert(&i.to_string())).try_collect()?;

            for atom in atoms {
                assert!(pool.contains(atom));
                assert_eq!(&pool[atom], atom.index().to_string());
            }
        }

        Ok(())
    }

    #[test]
    fn roundtrip_serialize_deserialize() -> Result<()> {
        let mut pool = StringPool::new();
        let a = pool.insert("a")?;
        let b = pool.insert("b")?;
        let c = pool.insert("c")?;

        let bytes = postcard::to_allocvec(&(pool, a, b, c))?;
        let (pool, a2, b2, c2) = postcard::from_bytes::<(StringPool, Atom, Atom, Atom)>(&bytes)?;

        assert_eq!(&pool[a], "a");
        assert_eq!(&pool[b], "b");
        assert_eq!(&pool[c], "c");

        assert_eq!(&pool[a2], "a");
        assert_eq!(&pool[b2], "b");
        assert_eq!(&pool[c2], "c");

        Ok(())
    }
}
