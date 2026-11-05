var effects = '';
function key() { effects += 'k'; return 'm'; }
function arg() { effects += 'a'; return 4; }
function method(x) { return this.value + x; }
var object = {value: 7, m: method, inner: {value: 8, m: method}};
function optional(o) {
    effects = '';
    var a = o?.inner.m(arg());
    var b = o?.[key()]?.(arg());
    var c = o?.missing?.field[key()](arg());
    var d = (o?.m)?.(arg());
    var e = o?.m.call(o, 2);
    return [a, b, c, d, e, effects].join('|');
}
function grouped(o) { return (o?.m)(arg()); }
function groupedElement(o) { return (o?.[key()])(arg()); }
function returnedCall(o) { 'use strict'; return (o?.())(); }
function receiver() { 'use strict'; return this; }
function returnReceiver() { return receiver; }
function coalesce(a) { var n = 0; var b = a ?? ++n; return [b, n, (a ?? 3) ?? 4].join('|'); }
function nullishAssign(o) {
    effects = '';
    var result = o[key()] ??= arg();
    return [result, o.m, effects].join('|');
}
function bindingAssign(x) { x ??= function () {}; return typeof x === 'function' ? x.name : x; }
var convert = {toString: function () { effects += 's'; return 'text'; }, valueOf: function () { effects += 'v'; return 9; }};
function template(x) { effects = ''; var text = `a${x}b${effects}c${null}${undefined}${false}`; return text + '|' + effects; }
function cooked() { return [`\n\t\u{1F600}\uD800`.length, `\uD800`.charCodeAt(0), ``, `plain`].join('|'); }
function symbolTemplate(x) { return `${x}${arg()}`; }
function labels() {
    var out = [], captured = [];
    outer: alias: for (let i = 0; i < 4; i++) {
        { let x = i + 10;
          for (let j = 0; j < 3; j++) {
              { let y = j;
                captured.push(() => i + x + y);
                if (i === 0) continue alias;
                if (i === 2) break outer;
                if (j === 1) break;
                out.push(i + ':' + j);
              }
          }
        }
    }
    block: { let a = 99; out.push(a); break block; out.push('bad'); }
    var n = 0;
    loop: do { n++; inner: { if (n < 2) continue loop; break inner; } } while (n < 3);
    w: while (n < 5) { n++; switch(n) { case 4: continue w; default: break w; } }
    // Unlabelled break must skip the labelled block and reach the loop.
    for (;;) { named: { break; } out.push('bad'); }
    out.push(n, captured[0](), captured[1](), captured[2](), captured[3]());
    return out.join('|');
}
for (var run = 0; run < 3; run++) {
    print(optional(null)); print(optional(object));
    print(grouped(object)); print(groupedElement(object));
    effects = ''; try { grouped(null); } catch (e) { print((e instanceof TypeError) + '|' + effects); }
    print(returnedCall(returnReceiver) === undefined);
    print(coalesce(null)); print(coalesce(undefined)); print(coalesce(0)); print(coalesce(false)); print(coalesce(''));
    print(nullishAssign({m: null})); print(nullishAssign({m: 0}));
    print(bindingAssign(null)); print(bindingAssign(0));
    print(template(convert)); print(cooked());
    effects = ''; try { symbolTemplate(Symbol()); } catch (e) { print((e instanceof TypeError) + '|' + effects); }
    print(labels());
}
function optionalTail(n) { 'use strict'; return n === 0 ? 'done' : optionalTail?.(n - 1); }
function nullishTail(n) { 'use strict'; return (n === 0 ? 'done' : undefined) ?? nullishTail(n - 1); }
print(optionalTail(100)); print(nullishTail(100));
print('tier0 syntax ok');
