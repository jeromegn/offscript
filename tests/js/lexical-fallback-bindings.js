// Functions with block-level or function-level lexical declarations keep those
// bindings in their scopes (with TDZ checks) while their var and parameter
// bindings become locals or cached cells.
function check(value, label) { if (!value) throw new Error(label); }

function blockLexicals(n) {
    var sum = 0;
    for (var i = 0; i < n; i++) {
        let step = i + 1;
        const doubled = step * 2;
        { let step = 100; sum += step - 100; }
        sum += doubled - step;
    }
    return sum;
}
check(blockLexicals(10) === 55, 'block lexicals and shadowing ' + blockLexicals(10));

function functionLexical(x) {
    var before = typeof later;
    var tdz = false;
    try { later; } catch (error) { tdz = error instanceof ReferenceError; }
    let later = x * 2;
    return [before === 'undefined' ? 'no' : 'tdz', tdz, later];
}
var threw = false;
try { functionLexical(1); } catch (error) { threw = error instanceof ReferenceError; }
check(threw, 'typeof of a lexical in its TDZ throws');

function tdzRead(x) {
    var caught = false;
    try { read(); } catch (error) { caught = error instanceof ReferenceError; }
    const value = x;
    function read() { return value; }
    return [caught, read()];
}
var result = tdzRead(7);
check(result[0] === true && result[1] === 7, 'closure read in and after the TDZ');

var outer = 'global';
function shadowedName() {
    var seen = [outer];
    { let outer = 'block'; seen.push(outer); }
    seen.push(outer);
    return seen.join();
}
check(shadowedName() === 'global,block,global', 'block lexical shadows only inside its block');

function constAssign() {
    const fixed = 1;
    try { fixed = 2; } catch (error) { return error instanceof TypeError && fixed === 1; }
    return false;
}
check(constAssign(), 'assignment to const throws');

function counterWithClosure(start) {
    var shared = start;
    function bump(n) { shared += n; shared++; return shared; }
    { let unused = 0; }
    return [bump, function () { return shared; }];
}
var pair = counterWithClosure(10);
check(pair[0](5) === 16 && pair[0](1) === 18 && pair[1]() === 18, 'compound assignment through cached cells');
print('lexical fallback bindings ok');
