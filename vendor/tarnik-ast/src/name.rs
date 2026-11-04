//! Immutable IR names. Equality and ordering are textual, independent of allocation
//! addresses and worker scheduling; cloning shares the bytes across worker trees.
use std::{
    borrow::Borrow, cell::RefCell, cmp::Ordering, fmt, hash::BuildHasher, ops::Deref, sync::Arc,
};

// A direct-mapped thread-local cache avoids a process-wide lock. It holds at
// most 4,096 names and 128 KiB of text; long names bypass it. Worker caches die
// with their worker, while an idle compiler thread retains this fixed bound.
const CACHE_SLOTS: usize = 4096;
const CACHE_BYTES: usize = 128 * 1024;
const MAX_CACHED_NAME: usize = 128;
struct Cache {
    slots: Box<[Option<Arc<str>>]>,
    bytes: usize,
    hash: foldhash::fast::RandomState,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            slots: vec![None; CACHE_SLOTS].into_boxed_slice(),
            bytes: 0,
            hash: Default::default(),
        }
    }
}
impl Cache {
    fn intern(&mut self, text: &str) -> Arc<str> {
        let slot = (self.hash.hash_one(text) as usize) & (CACHE_SLOTS - 1);
        if let Some(name) = &self.slots[slot] {
            if name.as_ref() == text {
                return name.clone();
            }
        }
        let name: Arc<str> = Arc::from(text);
        let old_bytes = self.slots[slot].as_ref().map_or(0, |name| name.len());
        if self.bytes - old_bytes + text.len() <= CACHE_BYTES {
            self.bytes = self.bytes - old_bytes + text.len();
            self.slots[slot] = Some(name.clone());
        }
        name
    }
}
thread_local! { static CACHE: RefCell<Cache> = RefCell::new(Cache::default()); }

#[derive(Clone, Eq, Hash)]
pub struct Name(Arc<str>);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl Borrow<str> for Name {
    fn borrow(&self) -> &str {
        self.as_str()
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
    fn from(s: &str) -> Self {
        if s.len() > MAX_CACHED_NAME {
            Self(Arc::from(s))
        } else {
            CACHE.with(|cache| Self(cache.borrow_mut().intern(s)))
        }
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
        Arc::ptr_eq(&self.0, &other.0) || self.as_str() == other.as_str()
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::{BTreeSet, HashMap},
        hash::{Hash, Hasher},
    };
    #[test]
    fn content_semantics_across_allocations_and_threads() {
        let first = Name::from("$local");
        let copy = first.clone();
        assert!(Arc::ptr_eq(&first.0, &copy.0));
        let separate = std::thread::spawn(|| Name::from("$local")).join().unwrap();
        assert!(!Arc::ptr_eq(&first.0, &separate.0));
        assert_eq!(first, separate);
        assert_eq!(first.cmp(&separate), Ordering::Equal);
        let hash = |s: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s(&mut h);
            h.finish()
        };
        assert_eq!(hash(&|h| first.hash(h)), hash(&|h| "$local".hash(h)));
        let mut names = HashMap::new();
        names.insert(first.clone(), 1);
        assert_eq!(names.get("$local"), Some(&1));
        names.insert(separate, 2);
        assert_eq!(names.len(), 1);
        let sorted: BTreeSet<_> = [Name::from("$z"), first, Name::from("$a")]
            .into_iter()
            .collect();
        assert_eq!(
            sorted.into_iter().map(String::from).collect::<Vec<_>>(),
            ["$a", "$local", "$z"]
        );
    }
}

// Only the procedural macro enables this host-side feature. Runtime builds do
// not acquire a token-stream dependency for their names.
#[cfg(feature = "tokens")]
impl quote::ToTokens for Name {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        quote::ToTokens::to_tokens(self.as_str(), tokens);
    }
}
