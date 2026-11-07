/// Request-local address words. Ordinary units use four bytes per record:
/// a 30-bit byte address and the two-bit relocation kind. Larger addresses
/// and unknown masks retain the general representation, so the encoder keeps
/// its existing validation and range errors.
#[derive(Clone, Debug)]
pub enum DataRelocations {
    Compact(ferroscript_preparation_buffer::Table<u32>),
    Wide(Vec<(usize, u32)>),
}

impl PartialEq for DataRelocations {
    fn eq(&self, other: &Self) -> bool { self.iter().eq(other.iter()) }
}
impl Eq for DataRelocations {}

impl Default for DataRelocations {
    fn default() -> Self { Self::Compact(ferroscript_preparation_buffer::table()) }
}

impl DataRelocations {
    #[inline]
    pub fn len(&self) -> usize {
        match self { Self::Compact(words) => words.len(), Self::Wide(words) => words.len() }
    }
    #[inline]
    pub fn is_empty(&self) -> bool { self.len() == 0 }
    #[inline]
    pub fn capacity(&self) -> usize {
        match self { Self::Compact(words) => words.capacity(), Self::Wide(words) => words.capacity() }
    }
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        match self { Self::Compact(words) => words.reserve(additional), Self::Wide(words) => words.reserve(additional) }
    }
    #[inline]
    pub fn reserve_exact(&mut self, additional: usize) {
        match self { Self::Compact(words) => words.reserve_exact(additional), Self::Wide(words) => words.reserve_exact(additional) }
    }
    #[inline(always)]
    pub fn push(&mut self, (at, mask): (usize, u32)) {
        match self {
            Self::Compact(words) => {
                let kind = match mask { 0 => Some(0), 0x8000_0000 => Some(1), 1 => Some(2), 2 => Some(3), _ => None };
                if at < 1 << 30 {
                    if let Some(kind) = kind {
                        words.push(at as u32 | kind << 30);
                        return;
                    }
                }
            }
            Self::Wide(words) => { words.push((at, mask)); return; }
        }
        self.promote((at, mask));
    }
    // Keep allocation/conversion out of the per-operand insertion path.
    #[cold]
    #[inline(never)]
    fn promote(&mut self, record: (usize, u32)) {
        let Self::Compact(words) = self else { unreachable!("already wide"); };
        // A single promotion per request, with no truncation. The compact
        // allocation is released as soon as conversion ends.
        let mut wide = Vec::with_capacity(words.len() + 1);
        wide.extend(words.iter().copied().map(unpack));
        wide.push(record);
        *self = Self::Wide(wide);
    }
    #[inline]
    pub fn extend(&mut self, words: impl IntoIterator<Item = (usize, u32)>) {
        let words = words.into_iter();
        self.reserve(words.size_hint().0);
        for word in words { self.push(word); }
    }
    #[inline]
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (usize, u32)> + '_ {
        let (compact, wide) = match self {
            Self::Compact(words) => (words.as_slice(), &[][..]),
            Self::Wide(words) => (&[][..], words.as_slice()),
        };
        // Iterators borrow the table; encoding never materializes wide copies.
        RelocationsIter { compact: compact.iter(), wide: wide.iter() }
    }
}

struct RelocationsIter<'a> {
    compact: std::slice::Iter<'a, u32>,
    wide: std::slice::Iter<'a, (usize, u32)>,
}
impl Iterator for RelocationsIter<'_> {
    type Item = (usize, u32);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.compact.next().copied().map(unpack)
            .or_else(|| self.wide.next().copied())
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len(); (len, Some(len))
    }
}

#[inline]
fn unpack(word: u32) -> (usize, u32) {
    const MASKS: [u32; 4] = [0, 0x8000_0000, 1, 2];
    ((word & 0x3fff_ffff) as usize, MASKS[(word >> 30) as usize])
}
impl ExactSizeIterator for RelocationsIter<'_> {
    fn len(&self) -> usize { self.compact.len() + self.wide.len() }
}

impl From<Vec<(usize, u32)>> for DataRelocations {
    fn from(words: Vec<(usize, u32)>) -> Self {
        let mut records = Self::default();
        records.extend(words);
        records
    }
}
