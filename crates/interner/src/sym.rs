use core::num::NonZeroU32;

/// The engine-owned string symbol type.
///
/// This symbol type is internally a `NonZeroU32`, which makes it four bytes in size and it's
/// optimized so that it can occupy four bytes even in an `Option` type.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(transparent)
)]
#[cfg_attr(feature = "arbitrary", derive(arbitrary::Arbitrary))]
#[allow(clippy::unsafe_derive_deserialize)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sym {
    value: NonZeroU32,
}

impl Sym {
    /// Creates a new [`Sym`] from the provided `value`, or returns `None` if `index` is zero.
    pub(super) fn new(value: usize) -> Option<Self> {
        u32::try_from(value).ok().and_then(NonZeroU32::new).map(|value| Self { value })
    }

    /// Creates a new [`Sym`] from the provided `value`, without checking if `value` is not zero
    ///
    /// # Safety
    ///
    /// `value` must be in 1..=u32::MAX.
    pub(super) const unsafe fn new_unchecked(value: usize) -> Self {
        Self {
            value:
            // SAFETY: The caller must ensure the invariants of the function.
            unsafe {
                NonZeroU32::new_unchecked(value as u32)
            },
        }
    }

    /// Checks if this symbol is one of the [reserved identifiers][spec] of the ECMAScript
    /// specification, excluding `await` and `yield`
    ///
    /// [spec]: https://tc39.es/ecma262/#prod-ReservedWord
    #[inline]
    #[must_use]
    pub fn is_reserved_identifier(self) -> bool {
        (Self::BREAK..=Self::WITH).contains(&self)
    }

    /// Checks if this symbol is one of the [strict reserved identifiers][spec] of the ECMAScript
    /// specification.
    ///
    /// [spec]: https://tc39.es/ecma262/#prod-ReservedWord
    #[inline]
    #[must_use]
    pub fn is_strict_reserved_identifier(self) -> bool {
        (Self::IMPLEMENTS..=Self::YIELD).contains(&self)
    }

    /// Returns the internal value of the [`Sym`]
    #[inline]
    #[must_use]
    pub const fn get(self) -> usize {
        self.value.get() as usize
    }
}

// One ordered declaration owns both encodings and the stable symbol IDs.
pub(super) const fn ascii_units<const N: usize>(text: &str) -> [u16; N] {
    let bytes = text.as_bytes();
    assert!(bytes.len() == N);
    let mut units = [0; N];
    let mut index = 0;
    while index < N {
        assert!(bytes[index].is_ascii());
        units[index] = bytes[index] as u16;
        index += 1;
    }
    units
}

macro_rules! symbols {
    ($($name:ident = $index:literal => $text:literal),* $(,)?) => {
        impl Sym {
            $(pub const $name: Self = unsafe { Self::new_unchecked($index) };)*
        }
        pub(super) static COMMON_STRINGS_UTF8: phf::OrderedSet<&str> = phf::phf_ordered_set! { $($text),* };
        pub(super) static COMMON_STRINGS_UTF16: &[&[u16]] = &[$(&ascii_units::<{ $text.len() }>($text)),*];
    };
}

symbols! {
    BREAK = 1 => "break",
    CASE = 2 => "case",
    CATCH = 3 => "catch",
    CLASS = 4 => "class",
    CONST = 5 => "const",
    CONTINUE = 6 => "continue",
    DEBUGGER = 7 => "debugger",
    DEFAULT = 8 => "default",
    DELETE = 9 => "delete",
    DO = 10 => "do",
    ELSE = 11 => "else",
    ENUM = 12 => "enum",
    EXPORT = 13 => "export",
    EXTENDS = 14 => "extends",
    FALSE = 15 => "false",
    FINALLY = 16 => "finally",
    FOR = 17 => "for",
    FUNCTION = 18 => "function",
    IF = 19 => "if",
    IMPORT = 20 => "import",
    IN = 21 => "in",
    INSTANCEOF = 22 => "instanceof",
    NEW = 23 => "new",
    NULL = 24 => "null",
    RETURN = 25 => "return",
    SUPER = 26 => "super",
    SWITCH = 27 => "switch",
    THIS = 28 => "this",
    THROW = 29 => "throw",
    TRUE = 30 => "true",
    TRY = 31 => "try",
    TYPEOF = 32 => "typeof",
    VAR = 33 => "var",
    VOID = 34 => "void",
    WHILE = 35 => "while",
    WITH = 36 => "with",
    IMPLEMENTS = 37 => "implements",
    INTERFACE = 38 => "interface",
    LET = 39 => "let",
    PACKAGE = 40 => "package",
    PRIVATE = 41 => "private",
    PROTECTED = 42 => "protected",
    PUBLIC = 43 => "public",
    STATIC = 44 => "static",
    YIELD = 45 => "yield",
    EMPTY_STRING = 46 => "",
    PROTOTYPE = 47 => "prototype",
    CONSTRUCTOR = 48 => "constructor",
    ARGUMENTS = 49 => "arguments",
    EVAL = 50 => "eval",
    REGEXP = 51 => "RegExp",
    GET = 52 => "get",
    SET = 53 => "set",
    MAIN = 54 => "<main>",
    RAW = 55 => "raw",
    ANONYMOUS = 56 => "anonymous",
    ASYNC = 57 => "async",
    OF = 58 => "of",
    TARGET = 59 => "target",
    AS = 60 => "as",
    FROM = 61 => "from",
    __PROTO__ = 62 => "__proto__",
    NAME = 63 => "name",
    AWAIT = 64 => "await",
    DEFAULT_EXPORT = 65 => "*default*",
    META = 66 => "meta",
}
