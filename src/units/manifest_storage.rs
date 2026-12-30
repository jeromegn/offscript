//! Keep the manifest's large immutable strings in the verified cache mapping.
//! Small structural fields still use ordinary owned postcard decoding.
use super::*;

/// Immutable manifest text, owned during runtime construction and shared from
/// the cache mapping on load. Cloning mapped text keeps its backing file alive.
#[derive(Clone, Debug)]
pub struct Text(Storage);

#[derive(Clone, Debug)]
enum Storage {
    Owned(String),
    #[cfg(unix)]
    Mapped {
        bytes: std::sync::Arc<crate::runtime_cache::MappedFile>,
        range: std::ops::Range<usize>,
    },
}
impl Text {
    /// The immutable text; accessing it does not decode or allocate.
    pub fn as_str(&self) -> &str {
        self
    }
}
impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self
    }
}
impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::from(text.to_owned())
    }
}
impl Default for Text {
    fn default() -> Self {
        Self(Storage::Owned(String::new()))
    }
}
impl From<String> for Text {
    fn from(text: String) -> Self {
        Self(Storage::Owned(text))
    }
}
impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        match &self.0 {
            Storage::Owned(text) => text,
            #[cfg(unix)]
            Storage::Mapped { bytes, range } => {
                // Construction validates both UTF-8 and the mapping range.
                unsafe { std::str::from_utf8_unchecked(&bytes.as_ref().as_ref()[range.clone()]) }
            }
        }
    }
}
impl Serialize for Text {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self)
    }
}
impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(unix)]
#[derive(Deserialize)]
struct BorrowedEntities<'a> {
    #[serde(borrow)]
    text: &'a str,
    index: super::entity_index::Index,
}

pub(super) fn load(store: &FileStore, name: &str) -> Option<Manifest> {
    #[cfg(unix)]
    if let Some(mapping) = store
        .bytes(name, STORED_LIMIT)
        .and_then(|bytes| bytes.map())
    {
        let mapping = std::sync::Arc::new(mapping);
        let bytes = mapping.as_ref().as_ref();
        let manifest: Manifest<BorrowedEntities<'_>, &str, Table<TableNames<&str>>> = postcard::from_bytes(bytes).ok()?;
        let text = |text: &str| {
            let start = text.as_ptr() as usize - bytes.as_ptr() as usize;
            // Borrowed postcard strings are slices of this exact input.
            assert!(start <= bytes.len() && text.len() <= bytes.len() - start);
            Text(Storage::Mapped {
                bytes: mapping.clone(),
                range: start..start + text.len(),
            })
        };
        let manifest = manifest.map_storage(
            |entity| Entities {
                text: text(entity.text),
                index: entity.index,
            },
            text,
            |table| Table {
                signature: table.signature,
                functions: TableNames { text: text(table.functions.text), ends: table.functions.ends },
            },
        );
        mapping.discard_resident();
        crate::timings::size(
            "mapped manifest strings",
            manifest.functions.text.len() + manifest.globals.text.len() + manifest.name_bytes.len() + manifest.call_context.len()
                + manifest.tables.values().map(|table| table.functions.text.len()).sum::<usize>(),
        );
        return Some(manifest);
    }
    // Off Unix, or under address-space pressure, retain the owned decoder.
    postcard::from_bytes(&store.read(name, STORED_LIMIT)?).ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn compact_metadata_manifest_survives_clone_replacement_and_eviction() -> Result<()> {
        let root = std::env::current_dir()?
            .join("target")
            .join(format!("manifest-mapping-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::for_test(&root)?;
        let entities = || {
            Entities::new(
                [
                    (
                        "$a".into(),
                        Entity {
                            import: "(global $a i32)".into(),
                            hash: 12,
                            constant: Some(9),
                        },
                    ),
                    (
                        "$é".into(),
                        Entity {
                            import: "(func $é)".into(),
                            hash: 34,
                            constant: None,
                        },
                    ),
                ]
                .into_iter()
                .collect(),
            )
            .unwrap()
        };
        let manifest: Manifest = Manifest {
            version: VERSION,
            entry: None,
            variant: "script".into(),
            options: 0,
            fingerprint: "test".into(),
            counters: BTreeMap::new(),
            template_source: 0,
            template_sites: 0,
            new_sites: 0,
            id: "test".into(),
            wasm_check: 0,
            types: Vec::new(),
            tables: [("$table".into(), Table {
                signature: "funcref".into(),
                functions: ["$a", "", "$é", ""].into_iter().collect(),
            })].into_iter().collect(),
            functions: entities(),
            globals: entities(),
            tags: BTreeMap::new(),
            names: vec![(10, 2)],
            name_bytes: "6100".to_owned().into(),
            data_end: 16,
            memory_pages: 1,
            call_observers: BTreeSet::new(),
            call_context: "$strictness_reader".to_owned().into(),
            non_collecting: BTreeSet::new(),
            referenced: BTreeSet::new(),
            host_functions: BTreeSet::new(),
        };
        let encoded = postcard::to_allocvec(&manifest)?;
        let file = "runtime-mapped-test.manifest";
        store.write(file, &encoded)?;
        let loaded = load(&store, file).unwrap();
        assert!(matches!(loaded.functions.text.0, Storage::Mapped { .. }));
        assert!(matches!(loaded.name_bytes.0, Storage::Mapped { .. }));
        assert!(matches!(loaded.call_context.0, Storage::Mapped { .. }));
        assert!(matches!(loaded.tables["$table"].functions.text.0, Storage::Mapped { .. }));
        assert_eq!(postcard::to_allocvec(&loaded)?, encoded);
        let clone = loaded.clone();
        drop(loaded);
        store.write(file, b"replacement")?;
        assert!(load(&store, file).is_none());
        std::fs::remove_file(root.join("runtimes").join(file))?;
        std::thread::spawn(move || {
            assert_eq!(clone.functions.get("$é").unwrap().import, "(func $é)");
            assert_eq!(clone.globals.get("$a").unwrap().constant, Some(9));
            assert_eq!(&*clone.name_bytes, "6100");
            assert_eq!(clone.tables["$table"].functions.iter().collect::<Vec<_>>(), ["$a", "", "$é", ""]);
            assert_eq!(postcard::to_allocvec(&clone).unwrap(), encoded);
        })
        .join()
        .unwrap();
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
