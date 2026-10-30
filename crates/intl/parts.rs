//! Formatted text with ICU4X's parts.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use writeable::{Part, PartsWrite, Writeable};

/// Formatted text and the ranges of every part ICU4X wrote: category,
/// name, start and end.
pub(crate) struct Collector {
    pub(crate) text: String,
    pub(crate) parts: Vec<(&'static str, &'static str, usize, usize)>,
}

impl fmt::Write for Collector {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.text.push_str(s);
        Ok(())
    }
}

impl PartsWrite for Collector {
    type SubPartsWrite = Self;
    fn with_part(&mut self, part: Part, mut f: impl FnMut(&mut Self) -> fmt::Result) -> fmt::Result {
        let start = self.text.len();
        f(self)?;
        self.parts.push((part.category, part.value, start, self.text.len()));
        Ok(())
    }
}

pub(crate) fn collect(formatted: &impl Writeable) -> Collector {
    let mut collector = Collector { text: String::new(), parts: Vec::new() };
    let _ = formatted.write_to_parts(&mut collector);
    collector
}

impl Collector {
    /// The innermost part of `category` around byte `index`.
    pub(crate) fn innermost(&self, index: usize, category: &str) -> Option<&'static str> {
        self.parts
            .iter()
            .filter(|&&(c, _, start, end)| c == category && start <= index && index < end)
            .min_by_key(|&&(_, _, start, end)| end - start)
            .map(|&(_, name, _, _)| name)
    }
}
