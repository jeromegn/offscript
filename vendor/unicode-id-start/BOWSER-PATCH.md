Base: unicode-id-start 1.1.2, preserving its API and lookup implementation.
`src/tables.rs` is taken unchanged from unicode-id-start 1.4.0 (Unicode 17.0).
The Unicode license is updated with the tables. No Unicode 18 draft data is used.

TSRS pins this dependency to exactly 1.1.2, so updating only Cargo.lock cannot
update oxc's identifier tables. This patch also updates TSRS's identifier data.
Remove the patch when all frontends can resolve a Unicode-17 dependency.

Array payloads grow by 361 bytes (TRIE_START +9, LEAF +352); including alignment,
static table storage grows by 328 bytes. There is no runtime allocation or new
lookup operation. Oxc's identifier and regex-group-name validators share it.
