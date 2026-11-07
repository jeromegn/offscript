// Run with FERROSCRIPT_EMISSION_SCOPES=compact to exercise the semantic-table
// ownership boundary even though this script is below the large-script cutoff.
function check(value, message) { if (!value) throw new Error(message); }
var shared = 1;
function factory(seed) {
    var value = seed;
    function read() { return value + shared; }
    let shadow = 7;
    return [read, function(delta) { value += delta; }, () => shadow];
}
var functions = factory(10);
functions[1](3);
shared = 2;
check(functions[0]() === 15 && functions[2]() === 7, 'cross-statement captures');
function blocks(flag) {
    var value = 'outer';
    { let value = 'inner'; if (flag) return () => value; }
    return () => value;
}
check(blocks(true)() === 'inner' && blocks(false)() === 'outer', 'lexical ownership');
function annex(flag) {
    var f = 'before';
    if (flag) { function f() { return 'after'; } }
    return f;
}
check(annex(false) === 'before' && annex(true)() === 'after', 'Annex B binding');
function args(value) {
    var read = () => arguments[0];
    value += 4;
    return read;
}
check(args(5)() === 9, 'mapped arguments capture');
class Named {
    #value = 3;
    method() { return () => [Named, this.#value]; }
}
var alias = Named;
var closure = new Named().method();
Named = null;
check(closure()[0] === alias && closure()[1] === 3, 'class self and private capture');
var loop = [];
for (let i = 0; i < 3; i++) loop.push(() => i);
check(loop[0]() === 0 && loop[2]() === 2, 'iteration binding identity');
print('emission scopes ok');
