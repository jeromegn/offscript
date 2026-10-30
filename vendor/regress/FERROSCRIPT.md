# Ferroscript's regress patch

This is `regress` 0.12.0 from crates.io (repository commit
`aae35dee1596cc9a9caaad2425b088081c09e5d5`) with its license files. Boa's
parser uses it to validate regular expression literals, and
`crates/regex-engine` compiles it to Wasm for the engine embedded in every
program (docs/regexp-engine.md). Local changes:

- `Regex::exec_utf16` and `BacktrackExecutor::exec_into` match UTF-16 input
  from a code unit index, optionally only at that index (the `y` flag), and
  write capture offsets into a caller buffer instead of allocating a `Match`
  and cloning the group names for every match. `capture_group_count` and
  `capture_group_names` expose the compiled program's groups.
- `Utf16Input` reads code units as characters when it is not in Unicode
  mode, like `Ucs2Input`, so `exec_utf16` uses it for every pattern and the
  Wasm build carries one instance of the backtracker. (`find_from_utf16`
  therefore no longer pairs surrogates for patterns without u or v.)
- A backreference to a name shared by several groups is the concatenation of
  their backreferences instead of an alternation, so it matches the one group
  that participated (duplicate named groups, ES2025).
- Group names combine a surrogate pair into one code point when the pattern
  is parsed as code units (no `u` flag).
- `unicodetables.rs` is rewritten by `scripts/pack-regress-tables.py`: range
  and emoji-sequence tables are compact byte strings decoded on first use by
  `src/packed.rs`, and RGI_Emoji is decoded as the union of the six emoji
  sequence properties it consists of (the script checks this). Rerun the
  script after regenerating the tables.
