# FerroScript's Boa interner patch

This is `boa_interner` 0.20.0 from crates.io (the same Boa release as
`vendor/boa-parser` and `vendor/boa-ast`, whose license files these are).

`Interner::get_or_intern` keeps every new string in UTF-8 as well as
UTF-16. For UTF-16 input that is all ASCII, the UTF-8 form is now made by
narrowing each unit instead of `String::from_utf16`'s decoding; the result
is the same string. The string literals of YouTube's inline scripts spent
6.7 M instructions there.
