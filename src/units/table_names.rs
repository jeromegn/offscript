//! Immutable table entries: one UTF-8 string and end offsets, with no owned
//! allocation per function. Cache loads borrow the string from the manifest.
use super::ManifestText;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize)]
pub struct TableNames<S = ManifestText> {
    pub(super) text: S,
    pub(super) ends: Vec<usize>,
}

impl<S: AsRef<str>> TableNames<S> {
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &str> {
        let text = self.text.as_ref();
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let name = &text[start..end];
            start = end;
            name
        })
    }
}

impl<S: AsRef<str>> std::ops::Index<usize> for TableNames<S> {
    type Output = str;
    fn index(&self, at: usize) -> &str {
        let start = at.checked_sub(1).map_or(0, |previous| self.ends[previous]);
        &self.text.as_ref()[start..self.ends[at]]
    }
}

impl<N: AsRef<str>> FromIterator<N> for TableNames {
    fn from_iter<T: IntoIterator<Item = N>>(names: T) -> Self {
        let names = names.into_iter();
        let mut ends = Vec::with_capacity(names.size_hint().0);
        let mut text = String::new();
        for name in names {
            text.push_str(name.as_ref());
            ends.push(text.len());
        }
        Self { text: text.into(), ends }
    }
}

impl<'de, S: Deserialize<'de> + AsRef<str>> Deserialize<'de> for TableNames<S> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw<S> {
            text: S,
            ends: Vec<usize>,
        }
        let Raw { text, ends } = Raw::<S>::deserialize(deserializer)?;
        let bytes = text.as_ref();
        let mut start = 0;
        for &end in &ends {
            if end < start || !bytes.is_char_boundary(end) {
                return Err(serde::de::Error::custom("invalid table name boundary"));
            }
            start = end;
        }
        if start != bytes.len() {
            return Err(serde::de::Error::custom("unindexed table name bytes"));
        }
        Ok(Self { text, ends })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_names_preserve_empty_unicode_and_reject_invalid_boundaries() {
        let names: TableNames = ["", "$é", "", "$last", ""].into_iter().collect();
        assert_eq!(names.iter().collect::<Vec<_>>(), ["", "$é", "", "$last", ""]);
        assert_eq!(&names[1], "$é");
        assert_eq!(&names[4], "");
        let bytes = postcard::to_allocvec(&names).unwrap();
        let owned: TableNames = postcard::from_bytes(&bytes).unwrap();
        let borrowed: TableNames<&str> = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(owned.iter().collect::<Vec<_>>(), borrowed.iter().collect::<Vec<_>>());
        assert_eq!(postcard::to_allocvec(&borrowed).unwrap(), bytes);
        assert_eq!(borrowed.text.as_ptr(), bytes[1..].as_ptr());
        for ends in [vec![2], vec![3, 1], vec![4], vec![]] {
            let invalid = TableNames { text: "$é", ends };
            let bytes = postcard::to_allocvec(&invalid).unwrap();
            assert!(postcard::from_bytes::<TableNames>(&bytes).is_err());
            assert!(postcard::from_bytes::<TableNames<&str>>(&bytes).is_err());
        }
        let empty: TableNames = TableNames::default();
        assert!(empty.is_empty());
        assert_eq!(empty.iter().len(), 0);
        let encoded = postcard::to_allocvec(&empty).unwrap();
        assert!(postcard::from_bytes::<TableNames>(&encoded).unwrap().is_empty());
    }
}
