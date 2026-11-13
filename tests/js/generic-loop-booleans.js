function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function range(value) {
  let lower = value >= 10;
  if (lower) lower = value <= 20;
  return lower ? 'yes' : 'no';
}
function logical(value) {
  return (value >= 10 && value <= 20) || (value === null && value !== undefined);
}
for (let i = 0; i < 40; i++) {
  same(range(15), 'yes', 'true comparison local');
  same(range(25), 'no', 'conditional overwrite');
  same(logical(5), false, 'and/or false');
  same(logical(15), true, 'and/or true');
  same(logical(null), true, 'null comparison');
}
let conversions = 0;
let number = {valueOf: function() { conversions++; return 15; }};
same(range(number), 'yes', 'object operands');
same(conversions, 2, 'comparison coercion order');
function defaults(branch) {
  var flag;
  let before = flag ? 1 : 0;
  if (branch) flag = 1 < 2;
  return before + (flag ? 2 : 0);
}
same(defaults(false), 0, 'uninitialized Boolean candidate');
same(defaults(true), 2, 'conditional initialization');
function copyDefault() {
  var source;
  let target = source;
  source = 1 < 2;
  return target ? 'wrong' : 'ok';
}
same(copyDefault(), 'ok', 'copy of default undefined');
function overwritten(branch) {
  let flag = 1 < 2;
  if (branch) flag = {valueOf: function() { throw new Error('truthiness must not coerce'); }};
  return flag && 'ok';
}
same(overwritten(true), 'ok', 'non-Boolean write');
function skipped() {
  var flag;
  let sum = 0, i = 0;
  while (i++ < 3) {
    if (i === 1) { if (flag) throw new Error('default'); continue; }
    flag = i < 3;
    if (flag) sum++;
  }
  return sum;
}
same(skipped(), 1, 'continue and backedge');
function caught() {
  var flag;
  try { throw 7; flag = 1 < 2; } catch (error) { if (flag) return 'wrong'; }
  flag = 2 < 1;
  return flag ? 'wrong' : 'ok';
}
same(caught(), 'ok', 'unreachable initialization');
// Method replacement must retain arbitrary values and their coercions.
function classify(text, index) {
  let code = text.charCodeAt(index);
  if (code >= 55296 && code <= 56319) return 'high';
  else if (code >= 56320 && code <= 57343) return 'low';
  return code < 128 ? 'ascii' : 'other';
}
same(classify('A', 0), 'ascii', 'intrinsic');
same(classify('A', 0.9), 'ascii', 'fractional index');
same(classify('A', 9), 'other', 'out of range NaN');
same(classify({charCodeAt: function() { return 55300; }}, 0), 'high', 'non-string receiver');
let original = String.prototype.charCodeAt;
String.prototype.charCodeAt = function() { return {valueOf: function() { conversions++; return 97; }}; };
conversions = 0;
same(classify('A', 0), 'ascii', 'replaced charCodeAt returning object');
same(conversions, 3, 'repeated coercions preserved');
String.prototype.charCodeAt = original;
console.log('generic loop booleans ok');
