# Unicode lowercase data

`unicode_lowercase_17.bin` contains the Unicode 17.0.0 default lowercase
mappings. It is generated from `UnicodeData.txt` simple lowercase mappings and
unconditional full mappings in `SpecialCasing.txt`; locale-specific mappings
are excluded. The one context-sensitive default mapping, `Final_Sigma`, is
handled by `case_mapping.js` using the Unicode 17 `Cased` and
`Case_Ignorable` ranges from `DerivedCoreProperties.txt`. These ranges are
stored as two immutable Wasm data segments: 158 eight-byte ranges (1,264 bytes)
for `Cased` and 464 ranges (3,712 bytes) for `Case_Ignorable`.

The generator merges inclusive ranges; the guest Wasm helper binary searches
them. Context scans skip complete UTF-16 code points in each direction and
stop at the first non-ignorable code point.

Sources:

- <https://www.unicode.org/Public/17.0.0/ucd/UnicodeData.txt>
- <https://www.unicode.org/Public/17.0.0/ucd/SpecialCasing.txt>
- <https://www.unicode.org/Public/17.0.0/ucd/DerivedCoreProperties.txt>
- UCD terms: <https://www.unicode.org/license.html>

The Unicode copyright and permission notice is in `UNICODE-LICENSE.txt`.
The mapping generator is `scripts/generate_unicode_lowercase.py`; the compact
context property tables are emitted by `scripts/generate_unicode_case_properties.py`.
The mapping table contains 1,488 sorted fixed-width 20-byte records (29,760 bytes), with at most
two output scalars per mapping. SHA-256:
`65150955a2c4642ee10b4fa2c7bb4cf7214d196ed905d2259db7308f71d08700`.
The `Cased` and `Case_Ignorable` table SHA-256 values are respectively
`ca99d22880de04e172ece76918de7926f030431894eb089f3a8382788d84e440` and
`58cfc6185b226312b830dd790ff0f2c95cdc577824c8fc5a8ecc2cadf3c1351f`.
