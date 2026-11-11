//! Per-body names usually contain short minified identifiers. Keep up to seven
//! ASCII bytes in an eight-byte entry; longer/non-ASCII spellings use the
//! existing owned string representation. Indices and insertion order are stable.
// Stored bodies (deferred `persisted`) keep the words and the spellings.
impl serde::Serialize for Names {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&(&self.words, self.heap.iter().map(|text| text.as_str()).collect::<Vec<_>>()), serializer)
    }
}
impl<'de> serde::Deserialize<'de> for Names {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (words, heap): (Vec<[u8; 8]>, Vec<&str>) = serde::Deserialize::deserialize(deserializer)?;
        Ok(Self { words, heap: heap.into_iter().map(compact_str::CompactString::from).collect() })
    }
}
#[derive(Default)]
pub(super) struct Names {
    pub(super) words: Vec<[u8; 8]>,
    pub(super) heap: Vec<compact_str::CompactString>,
}
impl Names {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self { words: Vec::with_capacity(capacity), heap: Vec::new() }
    }
    // Creation plans already own their names. Transfer fallback strings instead
    // of allocating and copying them again during materialization.
    pub(super) fn push_owned(&mut self, text: compact_str::CompactString) {
        if text.len() <= 7 && text.is_ascii() {
            self.push(&text);
        } else {
            let mut word = [0; 8];
            word[..4].copy_from_slice(&(self.heap.len() as u32).to_le_bytes());
            self.heap.push(text);
            self.words.push(word);
        }
    }
    pub(super) fn len(&self) -> usize { self.words.len() }
    pub(super) fn push(&mut self, text: &str) {
        let mut word = [0; 8];
        if text.len() <= 7 && text.is_ascii() {
            word[..text.len()].copy_from_slice(text.as_bytes());
            word[7] = 128 | text.len() as u8;
        } else {
            word[..4].copy_from_slice(&(self.heap.len() as u32).to_le_bytes());
            self.heap.push(text.into());
        }
        self.words.push(word);
    }
    pub(super) fn matches(&self, index: usize, text: &str) -> bool {
        let word = &self.words[index];
        if word[7] & 128 != 0 {
            word[..usize::from(word[7] & 127)] == *text.as_bytes()
        } else {
            self.heap[u32::from_le_bytes(word[..4].try_into().unwrap()) as usize] == text
        }
    }
    fn text<'a>(&'a self, word: &'a [u8; 8]) -> &'a str {
        if word[7] & 128 != 0 {
            std::str::from_utf8(&word[..usize::from(word[7] & 127)]).unwrap()
        } else {
            self.heap[u32::from_le_bytes(word[..4].try_into().unwrap()) as usize].as_str()
        }
    }
    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = &str> {
        self.words.iter().map(|word| self.text(word))
    }
    pub(super) fn retained_bytes(&self) -> usize {
        self.words.capacity() * 8 + self.heap.capacity() * std::mem::size_of::<compact_str::CompactString>()
            + self.heap.iter().filter(|name| name.is_heap_allocated()).map(|name| name.capacity()).sum::<usize>()
    }
}
impl std::ops::Index<usize> for Names {
    type Output = str;
    fn index(&self, index: usize) -> &str { self.text(&self.words[index]) }
}
