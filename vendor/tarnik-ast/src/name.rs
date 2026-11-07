//! Canonical, immutable IR names. Identity and hashing are constant-time;
//! ordering is lexical, so symbol allocation never determines emitted indices.
use std::{
    borrow::Borrow,
    cell::RefCell,
    cmp::Ordering,
    collections::HashMap,
    fmt,
    hash::{BuildHasher, Hash, Hasher},
    ops::Deref,
    sync::{Arc, Mutex, OnceLock, Weak},
};

const CACHE_SLOTS: usize = 4096;
const CACHE_BYTES: usize = 128 * 1024;
const MAX_CACHED_NAME: usize = 128;
const SHARDS: usize = 64;
fn hash_state() -> &'static foldhash::fast::RandomState {
    static HASH: OnceLock<foldhash::fast::RandomState> = OnceLock::new();
    HASH.get_or_init(Default::default)
}
fn text_hash(text: &str) -> u64 {
    hash_state().hash_one(text)
}
#[derive(Default)]
struct Shard {
    names: HashMap<u64, Weak<Entry>, foldhash::fast::RandomState>,
    // Only distinct strings with the same 64-bit hash need this allocation.
    collisions: HashMap<u64, Vec<Weak<Entry>>, foldhash::fast::RandomState>,
}
fn shard(hash: u64) -> &'static Mutex<Shard> {
    static SHARDS_TABLE: OnceLock<[Mutex<Shard>; SHARDS]> = OnceLock::new();
    &SHARDS_TABLE.get_or_init(|| std::array::from_fn(|_| Mutex::default()))
        [(hash as usize) & (SHARDS - 1)]
}
struct Entry {
    hash: u64,
    text: Box<str>,
}
impl Drop for Entry {
    fn drop(&mut self) {
        let mut table = shard(self.hash).lock().unwrap();
        let ptr = self as *const Entry;
        if table
            .names
            .get(&self.hash)
            .is_some_and(|entry| entry.as_ptr() == ptr)
        {
            table.names.remove(&self.hash);
            if let Some(entries) = table.collisions.get_mut(&self.hash) {
                if let Some(next) = entries.pop() {
                    table.names.insert(self.hash, next);
                }
            }
        } else if let Some(entries) = table.collisions.get_mut(&self.hash) {
            entries.retain(|entry| entry.as_ptr() != ptr);
        }
        if table.collisions.get(&self.hash).is_some_and(Vec::is_empty) {
            table.collisions.remove(&self.hash);
        }
        if table.collisions.capacity() > 16
            && table.collisions.len() * 8 < table.collisions.capacity()
        {
            let capacity = table.collisions.len() * 2;
            table.collisions.shrink_to(capacity);
        }
        // Release capacity after a large compilation, rather than retaining a
        // process-lifetime high-water mark. The live names own this index.
        if table.names.capacity() > 64 && table.names.len() * 8 < table.names.capacity() {
            let capacity = (table.names.len() * 2).max(32);
            table.names.shrink_to(capacity);
        }
    }
}
fn intern(text: &str, hash: u64) -> Name {
    // Upgraded, nonmatching collision entries must outlive the lock: their
    // destructor can acquire it if another thread releases the last owner.
    let mut deferred = Vec::new();
    let result;
    {
        let mut table = shard(hash).lock().unwrap();
        let primary = table.names.get(&hash).and_then(Weak::upgrade);
        let occupied = primary.is_some();
        if let Some(name) = primary {
            if name.text.as_ref() == text {
                return Name(name);
            }
            deferred.push(name);
        }
        if let Some(entries) = table.collisions.get(&hash) {
            for entry in entries {
                if let Some(name) = entry.upgrade() {
                    if name.text.as_ref() == text {
                        return Name(name);
                    }
                    deferred.push(name);
                }
            }
        }
        let name = Arc::new(Entry {
            hash,
            text: text.into(),
        });
        if occupied {
            table
                .collisions
                .entry(hash)
                .or_default()
                .push(Arc::downgrade(&name));
        } else {
            table.names.insert(hash, Arc::downgrade(&name));
        }
        result = Name(name);
    }
    result
}
struct Cache {
    slots: Box<[Option<Name>]>,
    bytes: usize,
    hash: foldhash::fast::RandomState,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            slots: vec![None; CACHE_SLOTS].into_boxed_slice(),
            bytes: 0,
            hash: hash_state().clone(),
        }
    }
}
impl Cache {
    fn intern(&mut self, text: &str) -> Name {
        let hash = self.hash.hash_one(text);
        if text.len() > MAX_CACHED_NAME {
            return intern(text, hash);
        }
        let slot = (hash as usize) & (CACHE_SLOTS - 1);
        if let Some(name) = &self.slots[slot] {
            if name.as_str() == text {
                return name.clone();
            }
        }
        let name = intern(text, hash);
        let old_bytes = self.slots[slot].as_ref().map_or(0, |name| name.len());
        if self.bytes - old_bytes + text.len() <= CACHE_BYTES {
            self.bytes = self.bytes - old_bytes + text.len();
            self.slots[slot] = Some(name.clone());
        }
        name
    }
}
thread_local! { static CACHE: RefCell<Cache> = RefCell::new(Cache::default()); }

#[derive(Clone)]
pub struct Name(Arc<Entry>);
impl Eq for Name {}
impl Hash for Name {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.0.hash);
    }
}
impl Name {
    pub fn as_str(&self) -> &str {
        &self.0.text
    }
}
impl Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
/// Textual lookup into a name-keyed collection. Unlike `str`, this hashes in
/// the same domain as `Name`. Prefer a `Name` key when it is already available.
#[repr(transparent)]
#[derive(Eq, PartialEq, Ord, PartialOrd)]
pub struct NameText(str);
impl NameText {
    pub fn new(text: &str) -> &Self {
        // A transparent str newtype has the same layout and validity as str.
        unsafe { &*(text as *const str as *const Self) }
    }
}
impl Hash for NameText {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(text_hash(&self.0));
    }
}
impl Borrow<NameText> for Name {
    fn borrow(&self) -> &NameText {
        NameText::new(self.as_str())
    }
}
impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl Default for Name {
    fn default() -> Self {
        Self::from("")
    }
}
impl From<&str> for Name {
    // Runtime builders contain thousands of literal names. Keep the TLS/cache
    // lookup shared: inlining it at each site adds megabytes of executable
    // pages that eager compilation must touch just to construct the runtime.
    #[inline(never)]
    fn from(s: &str) -> Self {
        CACHE.with(|cache| cache.borrow_mut().intern(s))
    }
}
impl From<String> for Name {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}
impl From<&String> for Name {
    fn from(s: &String) -> Self {
        Self::from(s.as_str())
    }
}
impl From<&Name> for Name {
    fn from(s: &Name) -> Self {
        s.clone()
    }
}
impl From<&Name> for String {
    fn from(s: &Name) -> Self {
        s.as_str().to_owned()
    }
}
impl From<Name> for String {
    fn from(s: Name) -> Self {
        s.as_str().to_owned()
    }
}
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}
impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}
impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Ord for Name {
    fn cmp(&self, other: &Self) -> Ordering {
        if Arc::ptr_eq(&self.0, &other.0) {
            Ordering::Equal
        } else {
            self.as_str().cmp(other.as_str())
        }
    }
}
impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
macro_rules! text_eq {
    ($ty:ty) => {
        impl PartialEq<$ty> for Name {
            fn eq(&self, other: &$ty) -> bool {
                self.as_str() == AsRef::<str>::as_ref(other)
            }
        }
        impl PartialEq<Name> for $ty {
            fn eq(&self, other: &Name) -> bool {
                AsRef::<str>::as_ref(self) == other.as_str()
            }
        }
    };
}
text_eq!(str);
text_eq!(&str);
text_eq!(String);

// Only the procedural macro enables this host-side feature. Runtime builds do
// not acquire a token-stream dependency for their names.
#[cfg(feature = "tokens")]
impl quote::ToTokens for Name {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        quote::ToTokens::to_tokens(self.as_str(), tokens);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_across_workers_eviction_and_long_names() {
        let text = "$cross_worker".repeat(100);
        let name = Name::from(text.as_str());
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let text = text.clone();
                std::thread::spawn(move || {
                    let name = Name::from(text);
                    for i in 0..10_000 {
                        let _ = Name::from(format!("$eviction{i}"));
                    }
                    name
                })
            })
            .collect();
        for worker in workers {
            assert!(Arc::ptr_eq(&name.0, &worker.join().unwrap().0));
        }
        let mut map = HashMap::new();
        map.insert(name.clone(), 1);
        assert_eq!(map.get(NameText::new(&text)), Some(&1));
        assert_eq!(map.get(&Name::from(text)), Some(&1));
    }

    #[test]
    fn collisions_and_dead_entries_preserve_identity() {
        // Force collisions without relying on finding one in the hash function.
        let hash = 1234567;
        let first = intern("$collision_first", hash);
        let second = intern("$collision_second", hash);
        assert_ne!(first, second);
        assert!(Arc::ptr_eq(&second.0, &intern("$collision_second", hash).0));
        let ptr = Arc::downgrade(&first.0);
        drop(first);
        assert!(ptr.upgrade().is_none());
        assert!(Arc::ptr_eq(&second.0, &intern("$collision_second", hash).0));
        drop(second);
        assert!(!shard(hash).lock().unwrap().names.contains_key(&hash));
        assert!(!shard(hash).lock().unwrap().collisions.contains_key(&hash));
    }
}
