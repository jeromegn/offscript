// Closures created before and after one sibling's first call share bindings,
// while separate lexical loop iterations retain independent environments.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var shared = (function () {
  let value = 1;
  return {
    read: function () { return value; },
    write: function (next) { value = next; },
    add: function (amount) { value += amount; return value; }
  };
})();
var readAlias = shared.read;
shared.write(10);
check(readAlias(), 10, 'mutation before first read');
check(shared.add(2), 12, 'sibling writes shared binding');
shared.write(20);
check(readAlias(), 20, 'mutation after healing');
check(readAlias === shared.read, true, 'healing preserves closure identity');

var readers = [], writers = [];
for (let iteration = 0; iteration < 5; iteration++) {
  let local = iteration;
  readers.push(function () { return local; });
  writers.push(function (next) { local = next; });
  if (iteration === 2) {
    check(readers[0](), 0, 'first instance before later creation');
    writers[1](41);
  }
}
check(readers.map(function (read) { return read(); }).join(), '0,41,2,3,4', 'all instances');
writers[3](43);
check(readers[3](), 43, 'closure created after sibling healed');
check(readers[0] === readers[1], false, 'different closures stay distinct');

var replaceable = function () { return 'before'; };
function callReplaceable() { return replaceable(); }
replaceable = function () { return 'first'; };
check(callReplaceable(), 'first', 'callee mutation before first call');
replaceable = function () { return 'second'; };
check(callReplaceable(), 'second', 'callee mutation after first call');
print('lazy recovery closures ok');
