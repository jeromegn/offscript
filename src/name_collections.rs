//! Name-keyed analysis collections: constant-time lookup, lexical iteration.
//! Sorting is materialized only when a consumer needs ordered traversal. The
//! snapshot is invalidated by key changes and retained only with the collection.
use std::{borrow::Borrow, hash::Hash, ops::Index, sync::OnceLock};
use tarnik_ast::Name;
type Table<V> = std::collections::HashMap<Name, V, foldhash::fast::FixedState>;

#[derive(Debug)]
pub(crate) struct NameMap<V> {
    table: Table<V>,
    sorted: OnceLock<Vec<Name>>,
}
impl<V> NameMap<V> {
    pub(crate) const fn new() -> Self {
        Self {
            table: Table::with_hasher(foldhash::fast::FixedState::with_seed(0)),
            sorted: OnceLock::new(),
        }
    }
    pub(crate) fn len(&self) -> usize {
        self.table.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.table.is_empty()
    }
    pub(crate) fn get<Q: ?Sized + Hash + Eq>(&self, key: &Q) -> Option<&V>
    where
        Name: Borrow<Q>,
    {
        self.table.get(key)
    }
    pub(crate) fn get_mut<Q: ?Sized + Hash + Eq>(&mut self, key: &Q) -> Option<&mut V>
    where
        Name: Borrow<Q>,
    {
        self.table.get_mut(key)
    }
    pub(crate) fn contains_key<Q: ?Sized + Hash + Eq>(&self, key: &Q) -> bool
    where
        Name: Borrow<Q>,
    {
        self.table.contains_key(key)
    }
    pub(crate) fn insert(&mut self, key: Name, value: V) -> Option<V> {
        match self.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut entry) => Some(entry.insert(value)),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(value);
                None
            }
        }
    }
    pub(crate) fn entry(&mut self, key: Name) -> std::collections::hash_map::Entry<'_, Name, V> {
        let entry = self.table.entry(key);
        if matches!(&entry, std::collections::hash_map::Entry::Vacant(_)) {
            self.sorted.take();
        }
        entry
    }
    pub(crate) fn remove<Q: ?Sized + Hash + Eq>(&mut self, key: &Q) -> Option<V>
    where
        Name: Borrow<Q>,
    {
        let value = self.table.remove(key);
        if value.is_some() {
            self.sorted.take();
        }
        value
    }
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Name, &mut V) -> bool) {
        self.table.retain(|k, v| keep(k, v));
        if self
            .sorted
            .get()
            .is_some_and(|keys| keys.len() != self.table.len())
        {
            self.sorted.take();
        }
    }
    pub(crate) fn clear(&mut self) {
        self.table.clear();
        self.sorted.take();
    }
    pub(crate) fn keys(&self) -> std::slice::Iter<'_, Name> {
        self.sorted
            .get_or_init(|| {
                let mut keys: Vec<_> = self.table.keys().cloned().collect();
                keys.sort_unstable();
                keys
            })
            .iter()
    }
    pub(crate) fn iter(&self) -> MapIter<'_, V> {
        MapIter {
            keys: self.keys(),
            table: &self.table,
        }
    }
    pub(crate) fn iter_mut(&mut self) -> std::vec::IntoIter<(&Name, &mut V)> {
        let mut entries: Vec<_> = self.table.iter_mut().collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
        entries.into_iter()
    }
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.iter_mut().map(|(_, v)| v)
    }
    pub(crate) fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }
}
pub(crate) struct MapIter<'a, V> {
    keys: std::slice::Iter<'a, Name>,
    table: &'a Table<V>,
}
impl<'a, V> Iterator for MapIter<'a, V> {
    type Item = (&'a Name, &'a V);
    fn next(&mut self) -> Option<Self::Item> {
        self.keys.next().map(|key| (key, &self.table[key]))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.keys.size_hint()
    }
}
impl<V> ExactSizeIterator for MapIter<'_, V> {}
impl<V> Default for NameMap<V> {
    fn default() -> Self {
        Self::new()
    }
}
impl<V: Clone> Clone for NameMap<V> {
    fn clone(&self) -> Self {
        Self {
            table: self.table.clone(),
            sorted: OnceLock::new(),
        }
    }
}
impl<V: PartialEq> PartialEq for NameMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.table == other.table
    }
}
impl<V: Eq> Eq for NameMap<V> {}
impl<V> FromIterator<(Name, V)> for NameMap<V> {
    fn from_iter<I: IntoIterator<Item = (Name, V)>>(items: I) -> Self {
        let mut map = Self::new();
        map.extend(items);
        map
    }
}
impl<V> Extend<(Name, V)> for NameMap<V> {
    fn extend<I: IntoIterator<Item = (Name, V)>>(&mut self, items: I) {
        self.sorted.take();
        self.table.extend(items);
    }
}
impl<'a, V> IntoIterator for &'a NameMap<V> {
    type Item = (&'a Name, &'a V);
    type IntoIter = MapIter<'a, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<V> IntoIterator for NameMap<V> {
    type Item = (Name, V);
    type IntoIter = std::vec::IntoIter<(Name, V)>;
    fn into_iter(self) -> Self::IntoIter {
        let mut entries: Vec<_> = self.table.into_iter().collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        entries.into_iter()
    }
}
impl<V, Q: ?Sized + Hash + Eq> Index<&Q> for NameMap<V>
where
    Name: Borrow<Q>,
{
    type Output = V;
    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("missing name")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NameSet(NameMap<()>);
impl NameSet {
    pub(crate) const fn new() -> Self {
        Self(NameMap::new())
    }
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn contains<Q: ?Sized + Hash + Eq>(&self, key: &Q) -> bool
    where
        Name: Borrow<Q>,
    {
        self.0.contains_key(key)
    }
    pub(crate) fn insert(&mut self, key: Name) -> bool {
        self.0.insert(key, ()).is_none()
    }
    pub(crate) fn remove<Q: ?Sized + Hash + Eq>(&mut self, key: &Q) -> bool
    where
        Name: Borrow<Q>,
    {
        self.0.remove(key).is_some()
    }
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, Name> {
        self.0.keys()
    }
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
    pub(crate) fn retain(&mut self, mut f: impl FnMut(&Name) -> bool) {
        self.0.retain(|k, _| f(k));
    }
    pub(crate) fn is_subset(&self, other: &Self) -> bool {
        self.0.table.keys().all(|k| other.contains(k))
    }
    pub(crate) fn is_disjoint(&self, other: &Self) -> bool {
        self.0.table.keys().all(|k| !other.contains(k))
    }
    pub(crate) fn difference<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a Name> {
        self.iter().filter(|key| !other.contains(*key))
    }
    pub(crate) fn intersection<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a Name> {
        self.iter().filter(|key| other.contains(*key))
    }
}
impl FromIterator<Name> for NameSet {
    fn from_iter<I: IntoIterator<Item = Name>>(items: I) -> Self {
        let mut set = Self::new();
        set.extend(items);
        set
    }
}
impl Extend<Name> for NameSet {
    fn extend<I: IntoIterator<Item = Name>>(&mut self, items: I) {
        self.0.extend(items.into_iter().map(|k| (k, ())));
    }
}
impl<'a> IntoIterator for &'a NameSet {
    type Item = &'a Name;
    type IntoIter = std::slice::Iter<'a, Name>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl IntoIterator for NameSet {
    type Item = Name;
    type IntoIter = std::vec::IntoIter<Name>;
    fn into_iter(self) -> Self::IntoIter {
        let mut keys: Vec<_> = self.0.table.into_keys().collect();
        keys.sort_unstable();
        keys.into_iter()
    }
}

impl<'a, V> IntoIterator for &'a mut NameMap<V> {
    type Item = (&'a Name, &'a mut V);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lexical_order_survives_lookup_mutation_and_worker_identity() {
        let mut map: NameMap<usize> = ["$z", "$b", "$a"]
            .into_iter()
            .enumerate()
            .map(|(i, key)| (Name::from(key), i))
            .collect();
        let keys =
            |map: &NameMap<usize>| map.keys().map(Name::as_str).collect::<Vec<_>>().join(" ");
        assert_eq!(keys(&map), "$a $b $z");
        let cross_worker = std::thread::spawn(|| Name::from("$b")).join().unwrap();
        assert_eq!(map.get(&cross_worker), Some(&1));
        *map.entry(cross_worker).or_default() = 7;
        map.insert("$c".into(), 9);
        map.remove(&Name::from("$a"));
        map.retain(|key, _| key != "$z");
        assert_eq!(keys(&map), "$b $c");
        assert_eq!(
            map.clone()
                .into_iter()
                .map(|(key, _)| String::from(key))
                .collect::<Vec<_>>(),
            ["$b", "$c"]
        );
        let set: NameSet = ["$z", "$b", "$a"].into_iter().map(Name::from).collect();
        let other: NameSet = ["$z", "$b"].into_iter().map(Name::from).collect();
        assert_eq!(
            set.difference(&other).map(Name::as_str).collect::<Vec<_>>(),
            ["$a"]
        );
        assert_eq!(
            set.intersection(&other)
                .map(Name::as_str)
                .collect::<Vec<_>>(),
            ["$b", "$z"]
        );
    }
}
