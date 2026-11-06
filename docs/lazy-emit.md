# Below-threshold native work follow-ups

Branch: `agent/lazy-emit`, base `512245dd`.

## Contextual computed method keys

Direct lazy eligibility previously examined a method's parameters and body,
while its first-call range parser also reparsed the creation key. A `yield`
key inside a generator therefore passed eligibility, failed range emission,
and fell back to native compilation even at infinity.

Preparation now walks computed keys for contextual syntax (`yield`, `await`,
`super`, `new.target`, private names). Such methods retain complete eager
bytecode, with the original creator, Scope layout, source and reflection.
Ordinary method keys retain lazy emission. The guard covers class and object
methods and associates the key with the exact function span so functions in
keys cannot consume another method's eligibility state.

The scan borrows the existing AST, allocates nothing and runs only for computed
keys. It adds no retained metadata or cache. Cold contextual methods now pay
bytecode emission during preparation; invoked methods avoid a failed range
parse, host allocation/copy and synchronous native compiler entry. Native
promotion at the configured threshold remains available. Cache identity: v65.

## Validation

Logs under `target/lazy-followups/` (uncommitted).
The existing `tier0-class-computed-suspension.js` fixture passes independently
at infinity in both compiler configurations: zero heat promotions, zero native
contexts, zero native bodies (previously four promotions per configuration).
Additional requested corpus/library validation follows with the resource fix.

Relevant Test262 directories: `language/expressions/class`,
`language/expressions/object`, `language/statements/using`.
