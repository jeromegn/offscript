// A loop header creates an environment even when the loop is a root statement.
// Repeated closure calls promote while their interpreted factories stay cold.
function forFactory() {
    var saved = [];
    for (let i = 0; i < 3; i++) saved.push(() => ++i);
    return saved;
}
function ofFactory() {
    var saved = [];
    for (const value of [4, 5, 6]) saved.push(() => value);
    return saved;
}
function inFactory() {
    var saved = [];
    for (let key in {a: 1, b: 2}) saved.push(() => key);
    return saved;
}
var loops = forFactory(), values = ofFactory(), keys = inFactory();
for (var round = 0; round < 3; round++) {
    var actual = loops.map(f => f()).join() + '|' + values.map(f => f()).join() + '|' + keys.map(f => f()).join();
    var expected = [1 + round, 2 + round, 3 + round].join() + '|4,5,6|a,b';
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
print('deferred loop owners ok');
