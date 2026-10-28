# Unicode uppercase data

`unicode_uppercase_17.bin` is generated from the Unicode 17.0.0 UCD files
`UnicodeData.txt` and `SpecialCasing.txt`. The former supplies simple uppercase
mappings; unconditional full mappings from the latter replace them. Conditional
locale/context mappings are excluded, matching default (locale-insensitive)
ECMAScript `String.prototype.toUpperCase` behavior.

Sources:

- <https://www.unicode.org/Public/17.0.0/ucd/UnicodeData.txt>
- <https://www.unicode.org/Public/17.0.0/ucd/SpecialCasing.txt>
- UCD terms: <https://www.unicode.org/license.html>

The Unicode copyright and permission notice is included in
`UNICODE-LICENSE.txt` alongside the generated data.

The table has 1,580 sorted fixed-width 20-byte records and occupies 31,600
bytes. SHA-256: `3f17ef0ce578ba518c738442826233162ba2d4740db8938feccdfd92d61d8a5b`.
The generator is `scripts/generate_unicode_uppercase.py`; run it with the two
UCD input paths and the desired output path.
