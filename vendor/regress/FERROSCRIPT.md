# Ferroscript's regress patch

This is `regress` 0.12.0 from crates.io (repository commit
`aae35dee1596cc9a9caaad2425b088081c09e5d5`) with its license files.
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
- `Regex::exec_utf16_with` takes an `ExecScratch` that keeps the
  backtracker's vectors between executions (a vector beyond 16 Ki entries is
  freed), and lookarounds save their groups on a reusable stack and backstop
  their backtracking with an `Exhausted` entry on the shared stack instead of
  allocating both per evaluation.
- With `utf16`, `CompiledRegex::unit_pred` (`src/unitpredicate.rs`) is a
  start predicate over code units (literal prefix or first-unit set) that the
  UTF-16 executor uses to skip positions (its FIRST-set walk loops over a
  chain of alternatives rather than recursing per alternative); runs of one-unit literal characters
  are emitted as one `Insn::Units`; brackets compile to `CompiledBracket`
  with a bitmap of the code points below 256; the backtrack stack's push is
  inlined.
- The browser work budget (`find_with_limit`, `src/budget.rs`) is behind the
  default feature `budget` rather than `std`, so the engine (default
  features off) does not check it at every backtracker step.
- `make_alt` builds a disjunction of more than 64 alternatives as a balanced
  tree of right-leaning chains of at most 64 (ordered alternation is
  associative), and the parser refuses a disjunction whose tree is deeper
  than 1,536 levels with "Regular expression is too deeply nested",
  measuring and dismantling it without recursion, so that the recursive IR
  passes and drops cannot exhaust the call stack.
- `unitpredicate` tracks where a node can match the empty string (only at
  the input's start behind `^`, only at its end before `$`, without the m
  flag, or anywhere) and what the matches that can only begin at the start
  begin with, so a pattern such as `/^\s*|\s*$/` gets a predicate (the
  start, the end, or a whitespace unit) instead of trying every position.
- `EnterLoop` saves the loop's data (iteration count and entry position) on
  the backtrack stack before resetting it. An enclosing loop's next iteration
  enters the inner loop again while backtrack entries of its previous entry
  are still on the stack; without the saved data, backtracking into them saw
  the new entry's counts. Upstream 0.12.0 then backtracks without end on
  nested counted loops over a nullable body (`/(?:(?:a*){2}){2}x/` against
  "a"), growing the backtrack stack until memory runs out, and gave wrong
  results for others. Only a loop that another loop encloses
  (`LoopFields::enclosed`, set by the emitter) can be entered again that
  way, so only it saves its data.
- `unitpredicate` also computes, for the positions after the input's start,
  the code units each match can have at offsets 0 to 7 from its start
  (`look`: lengths and per-offset sets through concatenation, alternation
  and loops; `^` without m makes a path impossible there; lookarounds,
  backreferences and string sets are unconstrained). When that is sharper
  than the first-unit set, the predicate becomes `UnitKind::Ahead`: it scans
  for the rarest offset's set and checks the others at each hit, and
  `first` tests the start. `find_unit` reads four units with one unaligned
  load.
- The single-character loop helpers' `unreachable!` no longer formats the
  instruction with `{:?}`, which kept `Insn`'s derived Debug code in the
  engine (52 KB of the Wasm, 35 KB of native code).
- `Insn::Alt` carries a guard: the unit its primary branch reads first when
  that branch begins (after capture group starts) with a one-unit `Char`, or
  with a `Units` outside a lookbehind (`emit::guard_alternatives`). Any other
  unit at the position goes to the secondary branch without a backtrack
  entry; acorn's keyword test `/^(?:break|case|...)$/` costs 34% less.
- The backtrack stack has a limit (`set_backtrack_limit`, in bytes; none by
  default here, 32 MiB in the engine) and grows with `try_reserve_exact`.
  When it cannot grow, `grow_bt` drops its entries and leaves one
  `Exhausted` at the bottom, so backtracking stops at once, and marks the
  overflow (a static flag);
  `exec_into` sees it after the attempt and `Regex::exec_utf16_with`
  returns None (an overflow) rather than a match, with the scratch emptied
  for the next execution.
- `Regex::exec_utf16_all` runs a global `replace`/`match` loop or
  `split`'s loop inside the engine with the executor set up once, writing
  each match's offsets to the next stride of a buffer. `exec_into` takes a
  `BATCH` const parameter so that the single and batched entries each get
  their own inlined copy; `with_scratch`, `into_scratch` and `may_start_at`
  are always inlined.
- When the work budget runs out (`budget::step` fails in `try_backtrack`),
  the attempt drops its backtrack entries down to its own `Exhausted` entry,
  as an attempt that fails does, and the executor's scan over start
  positions stops (`budget::exhausted`) instead of trying the next one, so
  `find_with_limit` returns its error at once. `api::tests` covers nested
  quantifiers, with and without a lookahead around them.
