// node:assert/strict — assert in strict mode: equal/deepEqual/notEqual/
// notDeepEqual are the strict variants.
import assert from 'node:assert';

const strict = assert.strict;

export default strict;
export const {
  AssertionError,
  CallTracker,
  deepEqual,
  deepStrictEqual,
  doesNotMatch,
  doesNotReject,
  doesNotThrow,
  equal,
  fail,
  ifError,
  match,
  notDeepEqual,
  notDeepStrictEqual,
  notEqual,
  notStrictEqual,
  ok,
  partialDeepStrictEqual,
  rejects,
  strictEqual,
  throws,
} = strict;
export { strict };
