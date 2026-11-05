function lexFactory(n) {
    const base = n;
    let x = base + 1;
    let get;
    { const base = x + 2; let live = 1; get = function () { try { return base + live; } finally {} }; live++; }
    return [() => x++, get];
}
let a = lexFactory(3), b = lexFactory(10);
print(a[0]()); print(a[0]()); print(a[0]()); print(a[1]()); print(b[1]());
function tdz() { return () => x; let x; }
try { tdz()(); } catch (e) { print(e instanceof ReferenceError); }
function constWrite() { const c = 1; return function () { c = 2; }; }
try { constWrite()(); } catch (e) { print(e instanceof TypeError); }
function iter() {
    let output = [];
    for (let i = 0; i < 5; i++) {
        { let v = i + 10; if (i === 1) continue; output.push(() => i + v); if (i === 3) break; }
    }
    return output;
}
let fns = iter(); print(fns[0]()); print(fns[1]()); print(fns[2]());
function varUnderLexical() { var x = 1; { let y = 2; var z = y + x; } return z; }
print(varUnderLexical());
function hoistedLex() { return read(); function read() { return value; } let value = 2; }
try { hoistedLex(); } catch (e) { print(e instanceof ReferenceError); }
function blockOnly() { { let x = 12; return x; } }
print(blockOnly());
function blockClosure() { { const x = 17; return () => x; } }
print(blockClosure()());
print('tier0 lexical ok');
