//! Runtime maps form an immutable base; a script owns only overrides/new
//! entries. Mutable whole-table passes retain a materializing fallback.
use std::{
    collections::{HashMap, hash_map},
    ops::Index,
    sync::Arc,
};
#[derive(Debug, Clone)]
pub struct OverlayMap<V> {
    base: Option<Arc<HashMap<String, V>>>,
    local: HashMap<String, V>,
}
pub struct Iter<'a, V> {
    local: hash_map::Iter<'a, String, V>,
    base: Option<hash_map::Iter<'a, String, V>>,
    map: &'a OverlayMap<V>,
}
impl<'a, V> Iterator for Iter<'a, V> {
    type Item = (&'a String, &'a V);
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(entry) = self.local.next() {
            return Some(entry);
        }
        let base = self.base.as_mut()?;
        base.find(|(key, _)| !self.map.local.contains_key(key.as_str()))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let local = self.local.len();
        let base = self.base.as_ref().map_or(0, |iter| iter.len());
        (
            local + base.saturating_sub(self.map.local.len()),
            Some(local + base),
        )
    }
}
impl<V> Default for OverlayMap<V> {
    fn default() -> Self {
        Self {
            base: None,
            local: HashMap::new(),
        }
    }
}
impl<V: Clone> OverlayMap<V> {
    pub fn freeze(&mut self) {
        if self.base.is_some() && self.local.is_empty() {
            return;
        }
        self.materialize();
        self.base = Some(Arc::new(std::mem::take(&mut self.local)));
    }
    fn materialize(&mut self) {
        if let Some(base) = self.base.take() {
            for (key, value) in base.iter() {
                if !self.local.contains_key(key) {
                    self.local.insert(key.clone(), value.clone());
                }
            }
        }
    }
    pub fn get(&self, key: &str) -> Option<&V> {
        self.local.get(key).or_else(|| self.base.as_ref()?.get(key))
    }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        if !self.local.contains_key(key) {
            if let Some(value) = self.base.as_ref().and_then(|base| base.get(key)) {
                self.local.insert(key.to_owned(), value.clone());
            }
        }
        self.local.get_mut(key)
    }
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    pub fn insert(&mut self, key: String, value: V) -> Option<V> {
        let inherited = if self.local.contains_key(&key) {
            None
        } else {
            self.get(&key).cloned()
        };
        self.local.insert(key, value).or(inherited)
    }
    pub fn entry(&mut self, key: String) -> hash_map::Entry<'_, String, V> {
        if !self.local.contains_key(&key) {
            if let Some(value) = self.base.as_ref().and_then(|base| base.get(&key)) {
                self.local.insert(key.clone(), value.clone());
            }
        }
        self.local.entry(key)
    }
    pub fn iter(&self) -> Iter<'_, V> {
        Iter {
            local: self.local.iter(),
            base: self.base.as_ref().map(|base| base.iter()),
            map: self,
        }
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, value)| value)
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.iter().map(|(key, _)| key)
    }
    pub fn values_mut(&mut self) -> hash_map::ValuesMut<'_, String, V> {
        self.materialize();
        self.local.values_mut()
    }
    pub fn retain(&mut self, keep: impl FnMut(&String, &mut V) -> bool) {
        self.materialize();
        self.local.retain(keep);
    }
    pub fn len(&self) -> usize {
        if self.base.is_none() {
            self.local.len()
        } else {
            self.iter().count()
        }
    }
    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
}
impl<V: Clone> Index<&str> for OverlayMap<V> {
    type Output = V;
    fn index(&self, key: &str) -> &V {
        self.get(key).expect("missing map entry")
    }
}
impl<V> FromIterator<(String, V)> for OverlayMap<V> {
    fn from_iter<I: IntoIterator<Item = (String, V)>>(iter: I) -> Self {
        Self {
            local: iter.into_iter().collect(),
            ..Self::default()
        }
    }
}
impl<'a, V: Clone> IntoIterator for &'a OverlayMap<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = Iter<'a, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<V: Clone> IntoIterator for OverlayMap<V> {
    type Item = (String, V);
    type IntoIter = hash_map::IntoIter<String, V>;
    fn into_iter(mut self) -> Self::IntoIter {
        self.materialize();
        self.local.into_iter()
    }
}
