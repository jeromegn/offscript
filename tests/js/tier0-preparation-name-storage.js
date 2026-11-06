// Name lookup scratch must not alias stored strings or truncate UTF-16 lengths.
function check(value, message) { if (!value) throw new Error(message); }
function thisIsALongAsciiFunctionIdentifierWhoseSpellingExceedsTheStackConversionLimit(a) { return a + 1; }
function 𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀(a) { return a + 2; }
var ascii = thisIsALongAsciiFunctionIdentifierWhoseSpellingExceedsTheStackConversionLimit;
var astral = 𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀;
check(ascii.name === 'thisIsALongAsciiFunctionIdentifierWhoseSpellingExceedsTheStackConversionLimit', 'long ASCII spelling');
check(astral.name === '𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀𐐀' && astral.name.length === 24, 'astral code units');
check(ascii(1) === 2 && astral(1) === 3, 'declaration keys');
var generator = function* 名前名前名前名前名前名前名前名前名前名前名前名前() { yield 7; };
check(generator.name === '名前名前名前名前名前名前名前名前名前名前名前名前', 'recipe name length');
check(generator().next().value === 7, 'generator body');
var object = {
  café() { return 4; },
  café() { return 5; },
  '🦊'() { return 6; },
  '': function () { return 8; },
  '\ud800': 9
};
check(object.café.name === 'café' && object.café.name === 'café', 'distinct spellings');
check(object.café() === 4 && object.café() === 5, 'distinct keys');
check(object['🦊'].name === '🦊' && object['🦊'].name.length === 2, 'method code units');
check(object[''].name === '' && object['']() === 8, 'empty key');
check(object['\ud800'] === 9, 'lone surrogate fallback');
// A later conversion must leave earlier canonical bytes unchanged.
check(ascii.name.length === 77 && astral.name.length === 24, 'stable cached strings');
// Deferred creation plans must transfer both inline and fallback binding names.
function namePlan(a, seven77, eight888, café, thisBindingNameRequiresHeapStorageBeyondCompactString) {
  return function () { return a + seven77 + eight888 + café + thisBindingNameRequiresHeapStorageBeyondCompactString; };
}
var nameClosure = namePlan('a', 'b', 'c', 'd', 'e');
check(nameClosure() === 'abcde' && nameClosure() === 'abcde', 'creation plan binding names');
print('preparation name storage ok');
