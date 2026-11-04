// A large arrow function body, as bundles wrap whole libraries in one
// (`((module) => { ... })(...)`): the compiler splits it into several
// functions like an ordinary body (docs/large-scripts.md). Its statements
// cycle through what crosses those boundaries, and through what an arrow
// takes from its enclosing function: this, arguments and new.target.
function check(c, m) { if (!c) throw new Error('large-arrow-split: ' + m); }
var log = [];
function Outer(a, b, early) {
  var self = this, outerArguments = arguments, target = new.target;
  var arrow = (x) => {
    check(typeof later === 'undefined', 'var hoisted as undefined');
    check(hoisted() === 42, 'function declaration hoisted');
    var counter = 0;
    let lex = 'lex';
    const k = a * 2 + x;
    var read = () => lateLet;
    try { read(); check(false, 'TDZ'); } catch (e) { check(e instanceof ReferenceError, 'TDZ error'); }
    var captured = [];
    counter += 0;
    captured.push(() => counter + 1 + a + x);
    if (early === 2) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label3: { if (counter >= 0) break label3; check(false, 'label 3'); }
    try { if (counter % 3 === 1) throw new Error('t4'); log.push('n4'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j5 = 0; j5 < 3; j5++) { if (j5 === 1) continue; counter += j5; }
    var v6 = { x: 6, y: [a, b, k, lex] };
    check(v6.x === 6 && v6.y[2] === k, 'object 7');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 9');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 12'); }
    function inner13(y) { return y + counter + a; } check(inner13(1) === 1 + counter + a, 'inner 13');
    counter += 0;
    captured.push(() => counter + 15 + a + x);
    if (early === 16) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label17: { if (counter >= 0) break label17; check(false, 'label 17'); }
    try { if (counter % 3 === 0) throw new Error('t18'); log.push('n18'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j19 = 0; j19 < 3; j19++) { if (j19 === 1) continue; counter += j19; }
    var v20 = { x: 20, y: [a, b, k, lex] };
    check(v20.x === 20 && v20.y[2] === k, 'object 21');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 23');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 26'); }
    function inner27(y) { return y + counter + a; } check(inner27(1) === 1 + counter + a, 'inner 27');
    counter += 0;
    captured.push(() => counter + 29 + a + x);
    if (early === 30) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label31: { if (counter >= 0) break label31; check(false, 'label 31'); }
    try { if (counter % 3 === 2) throw new Error('t32'); log.push('n32'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j33 = 0; j33 < 3; j33++) { if (j33 === 1) continue; counter += j33; }
    var v34 = { x: 34, y: [a, b, k, lex] };
    check(v34.x === 34 && v34.y[2] === k, 'object 35');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 37');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 40'); }
    function inner41(y) { return y + counter + a; } check(inner41(1) === 1 + counter + a, 'inner 41');
    counter += 0;
    captured.push(() => counter + 43 + a + x);
    if (early === 44) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label45: { if (counter >= 0) break label45; check(false, 'label 45'); }
    try { if (counter % 3 === 1) throw new Error('t46'); log.push('n46'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j47 = 0; j47 < 3; j47++) { if (j47 === 1) continue; counter += j47; }
    var v48 = { x: 48, y: [a, b, k, lex] };
    check(v48.x === 48 && v48.y[2] === k, 'object 49');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 51');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 54'); }
    function inner55(y) { return y + counter + a; } check(inner55(1) === 1 + counter + a, 'inner 55');
    counter += 0;
    captured.push(() => counter + 57 + a + x);
    if (early === 58) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label59: { if (counter >= 0) break label59; check(false, 'label 59'); }
    try { if (counter % 3 === 0) throw new Error('t60'); log.push('n60'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j61 = 0; j61 < 3; j61++) { if (j61 === 1) continue; counter += j61; }
    var v62 = { x: 62, y: [a, b, k, lex] };
    check(v62.x === 62 && v62.y[2] === k, 'object 63');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 65');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 68'); }
    function inner69(y) { return y + counter + a; } check(inner69(1) === 1 + counter + a, 'inner 69');
    counter += 0;
    captured.push(() => counter + 71 + a + x);
    if (early === 72) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label73: { if (counter >= 0) break label73; check(false, 'label 73'); }
    try { if (counter % 3 === 2) throw new Error('t74'); log.push('n74'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j75 = 0; j75 < 3; j75++) { if (j75 === 1) continue; counter += j75; }
    var v76 = { x: 76, y: [a, b, k, lex] };
    check(v76.x === 76 && v76.y[2] === k, 'object 77');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 79');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 82'); }
    function inner83(y) { return y + counter + a; } check(inner83(1) === 1 + counter + a, 'inner 83');
    counter += 0;
    captured.push(() => counter + 85 + a + x);
    if (early === 86) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label87: { if (counter >= 0) break label87; check(false, 'label 87'); }
    try { if (counter % 3 === 1) throw new Error('t88'); log.push('n88'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j89 = 0; j89 < 3; j89++) { if (j89 === 1) continue; counter += j89; }
    var v90 = { x: 90, y: [a, b, k, lex] };
    check(v90.x === 90 && v90.y[2] === k, 'object 91');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 93');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 96'); }
    function inner97(y) { return y + counter + a; } check(inner97(1) === 1 + counter + a, 'inner 97');
    counter += 0;
    captured.push(() => counter + 99 + a + x);
    if (early === 100) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label101: { if (counter >= 0) break label101; check(false, 'label 101'); }
    try { if (counter % 3 === 0) throw new Error('t102'); log.push('n102'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j103 = 0; j103 < 3; j103++) { if (j103 === 1) continue; counter += j103; }
    var v104 = { x: 104, y: [a, b, k, lex] };
    check(v104.x === 104 && v104.y[2] === k, 'object 105');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 107');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 110'); }
    function inner111(y) { return y + counter + a; } check(inner111(1) === 1 + counter + a, 'inner 111');
    counter += 0;
    captured.push(() => counter + 113 + a + x);
    if (early === 114) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label115: { if (counter >= 0) break label115; check(false, 'label 115'); }
    try { if (counter % 3 === 2) throw new Error('t116'); log.push('n116'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j117 = 0; j117 < 3; j117++) { if (j117 === 1) continue; counter += j117; }
    var v118 = { x: 118, y: [a, b, k, lex] };
    check(v118.x === 118 && v118.y[2] === k, 'object 119');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 121');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 124'); }
    function inner125(y) { return y + counter + a; } check(inner125(1) === 1 + counter + a, 'inner 125');
    counter += 0;
    captured.push(() => counter + 127 + a + x);
    if (early === 128) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label129: { if (counter >= 0) break label129; check(false, 'label 129'); }
    try { if (counter % 3 === 1) throw new Error('t130'); log.push('n130'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j131 = 0; j131 < 3; j131++) { if (j131 === 1) continue; counter += j131; }
    var v132 = { x: 132, y: [a, b, k, lex] };
    check(v132.x === 132 && v132.y[2] === k, 'object 133');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 135');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 138'); }
    function inner139(y) { return y + counter + a; } check(inner139(1) === 1 + counter + a, 'inner 139');
    counter += 0;
    captured.push(() => counter + 141 + a + x);
    if (early === 142) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label143: { if (counter >= 0) break label143; check(false, 'label 143'); }
    try { if (counter % 3 === 0) throw new Error('t144'); log.push('n144'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j145 = 0; j145 < 3; j145++) { if (j145 === 1) continue; counter += j145; }
    var v146 = { x: 146, y: [a, b, k, lex] };
    check(v146.x === 146 && v146.y[2] === k, 'object 147');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 149');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 152'); }
    function inner153(y) { return y + counter + a; } check(inner153(1) === 1 + counter + a, 'inner 153');
    counter += 0;
    captured.push(() => counter + 155 + a + x);
    if (early === 156) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label157: { if (counter >= 0) break label157; check(false, 'label 157'); }
    try { if (counter % 3 === 2) throw new Error('t158'); log.push('n158'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j159 = 0; j159 < 3; j159++) { if (j159 === 1) continue; counter += j159; }
    var v160 = { x: 160, y: [a, b, k, lex] };
    check(v160.x === 160 && v160.y[2] === k, 'object 161');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 163');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 166'); }
    function inner167(y) { return y + counter + a; } check(inner167(1) === 1 + counter + a, 'inner 167');
    counter += 0;
    captured.push(() => counter + 169 + a + x);
    if (early === 170) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label171: { if (counter >= 0) break label171; check(false, 'label 171'); }
    try { if (counter % 3 === 1) throw new Error('t172'); log.push('n172'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j173 = 0; j173 < 3; j173++) { if (j173 === 1) continue; counter += j173; }
    var v174 = { x: 174, y: [a, b, k, lex] };
    check(v174.x === 174 && v174.y[2] === k, 'object 175');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 177');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 180'); }
    function inner181(y) { return y + counter + a; } check(inner181(1) === 1 + counter + a, 'inner 181');
    counter += 0;
    captured.push(() => counter + 183 + a + x);
    if (early === 184) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label185: { if (counter >= 0) break label185; check(false, 'label 185'); }
    try { if (counter % 3 === 0) throw new Error('t186'); log.push('n186'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j187 = 0; j187 < 3; j187++) { if (j187 === 1) continue; counter += j187; }
    var v188 = { x: 188, y: [a, b, k, lex] };
    check(v188.x === 188 && v188.y[2] === k, 'object 189');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 191');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 194'); }
    function inner195(y) { return y + counter + a; } check(inner195(1) === 1 + counter + a, 'inner 195');
    counter += 0;
    captured.push(() => counter + 197 + a + x);
    if (early === 198) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label199: { if (counter >= 0) break label199; check(false, 'label 199'); }
    try { if (counter % 3 === 2) throw new Error('t200'); log.push('n200'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j201 = 0; j201 < 3; j201++) { if (j201 === 1) continue; counter += j201; }
    var v202 = { x: 202, y: [a, b, k, lex] };
    check(v202.x === 202 && v202.y[2] === k, 'object 203');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 205');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 208'); }
    function inner209(y) { return y + counter + a; } check(inner209(1) === 1 + counter + a, 'inner 209');
    counter += 0;
    captured.push(() => counter + 211 + a + x);
    if (early === 212) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label213: { if (counter >= 0) break label213; check(false, 'label 213'); }
    try { if (counter % 3 === 1) throw new Error('t214'); log.push('n214'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j215 = 0; j215 < 3; j215++) { if (j215 === 1) continue; counter += j215; }
    var v216 = { x: 216, y: [a, b, k, lex] };
    check(v216.x === 216 && v216.y[2] === k, 'object 217');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 219');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 222'); }
    function inner223(y) { return y + counter + a; } check(inner223(1) === 1 + counter + a, 'inner 223');
    counter += 0;
    captured.push(() => counter + 225 + a + x);
    if (early === 226) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label227: { if (counter >= 0) break label227; check(false, 'label 227'); }
    try { if (counter % 3 === 0) throw new Error('t228'); log.push('n228'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j229 = 0; j229 < 3; j229++) { if (j229 === 1) continue; counter += j229; }
    var v230 = { x: 230, y: [a, b, k, lex] };
    check(v230.x === 230 && v230.y[2] === k, 'object 231');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 233');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 236'); }
    function inner237(y) { return y + counter + a; } check(inner237(1) === 1 + counter + a, 'inner 237');
    counter += 0;
    captured.push(() => counter + 239 + a + x);
    if (early === 240) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label241: { if (counter >= 0) break label241; check(false, 'label 241'); }
    try { if (counter % 3 === 2) throw new Error('t242'); log.push('n242'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j243 = 0; j243 < 3; j243++) { if (j243 === 1) continue; counter += j243; }
    var v244 = { x: 244, y: [a, b, k, lex] };
    check(v244.x === 244 && v244.y[2] === k, 'object 245');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 247');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 250'); }
    function inner251(y) { return y + counter + a; } check(inner251(1) === 1 + counter + a, 'inner 251');
    counter += 0;
    captured.push(() => counter + 253 + a + x);
    if (early === 254) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label255: { if (counter >= 0) break label255; check(false, 'label 255'); }
    try { if (counter % 3 === 1) throw new Error('t256'); log.push('n256'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j257 = 0; j257 < 3; j257++) { if (j257 === 1) continue; counter += j257; }
    var v258 = { x: 258, y: [a, b, k, lex] };
    check(v258.x === 258 && v258.y[2] === k, 'object 259');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 261');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 264'); }
    function inner265(y) { return y + counter + a; } check(inner265(1) === 1 + counter + a, 'inner 265');
    counter += 0;
    captured.push(() => counter + 267 + a + x);
    if (early === 268) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label269: { if (counter >= 0) break label269; check(false, 'label 269'); }
    try { if (counter % 3 === 0) throw new Error('t270'); log.push('n270'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j271 = 0; j271 < 3; j271++) { if (j271 === 1) continue; counter += j271; }
    var v272 = { x: 272, y: [a, b, k, lex] };
    check(v272.x === 272 && v272.y[2] === k, 'object 273');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 275');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 278'); }
    function inner279(y) { return y + counter + a; } check(inner279(1) === 1 + counter + a, 'inner 279');
    counter += 0;
    captured.push(() => counter + 281 + a + x);
    if (early === 282) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label283: { if (counter >= 0) break label283; check(false, 'label 283'); }
    try { if (counter % 3 === 2) throw new Error('t284'); log.push('n284'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j285 = 0; j285 < 3; j285++) { if (j285 === 1) continue; counter += j285; }
    var v286 = { x: 286, y: [a, b, k, lex] };
    check(v286.x === 286 && v286.y[2] === k, 'object 287');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 289');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 292'); }
    function inner293(y) { return y + counter + a; } check(inner293(1) === 1 + counter + a, 'inner 293');
    counter += 0;
    captured.push(() => counter + 295 + a + x);
    if (early === 296) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label297: { if (counter >= 0) break label297; check(false, 'label 297'); }
    try { if (counter % 3 === 1) throw new Error('t298'); log.push('n298'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j299 = 0; j299 < 3; j299++) { if (j299 === 1) continue; counter += j299; }
    var v300 = { x: 300, y: [a, b, k, lex] };
    check(v300.x === 300 && v300.y[2] === k, 'object 301');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 303');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 306'); }
    function inner307(y) { return y + counter + a; } check(inner307(1) === 1 + counter + a, 'inner 307');
    counter += 0;
    captured.push(() => counter + 309 + a + x);
    if (early === 310) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label311: { if (counter >= 0) break label311; check(false, 'label 311'); }
    try { if (counter % 3 === 0) throw new Error('t312'); log.push('n312'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j313 = 0; j313 < 3; j313++) { if (j313 === 1) continue; counter += j313; }
    var v314 = { x: 314, y: [a, b, k, lex] };
    check(v314.x === 314 && v314.y[2] === k, 'object 315');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 317');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 320'); }
    function inner321(y) { return y + counter + a; } check(inner321(1) === 1 + counter + a, 'inner 321');
    counter += 0;
    captured.push(() => counter + 323 + a + x);
    if (early === 324) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label325: { if (counter >= 0) break label325; check(false, 'label 325'); }
    try { if (counter % 3 === 2) throw new Error('t326'); log.push('n326'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j327 = 0; j327 < 3; j327++) { if (j327 === 1) continue; counter += j327; }
    var v328 = { x: 328, y: [a, b, k, lex] };
    check(v328.x === 328 && v328.y[2] === k, 'object 329');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 331');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 334'); }
    function inner335(y) { return y + counter + a; } check(inner335(1) === 1 + counter + a, 'inner 335');
    counter += 0;
    captured.push(() => counter + 337 + a + x);
    if (early === 338) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label339: { if (counter >= 0) break label339; check(false, 'label 339'); }
    try { if (counter % 3 === 1) throw new Error('t340'); log.push('n340'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j341 = 0; j341 < 3; j341++) { if (j341 === 1) continue; counter += j341; }
    var v342 = { x: 342, y: [a, b, k, lex] };
    check(v342.x === 342 && v342.y[2] === k, 'object 343');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 345');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 348'); }
    function inner349(y) { return y + counter + a; } check(inner349(1) === 1 + counter + a, 'inner 349');
    counter += 0;
    captured.push(() => counter + 351 + a + x);
    if (early === 352) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label353: { if (counter >= 0) break label353; check(false, 'label 353'); }
    try { if (counter % 3 === 0) throw new Error('t354'); log.push('n354'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j355 = 0; j355 < 3; j355++) { if (j355 === 1) continue; counter += j355; }
    var v356 = { x: 356, y: [a, b, k, lex] };
    check(v356.x === 356 && v356.y[2] === k, 'object 357');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 359');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 362'); }
    function inner363(y) { return y + counter + a; } check(inner363(1) === 1 + counter + a, 'inner 363');
    counter += 0;
    captured.push(() => counter + 365 + a + x);
    if (early === 366) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label367: { if (counter >= 0) break label367; check(false, 'label 367'); }
    try { if (counter % 3 === 2) throw new Error('t368'); log.push('n368'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j369 = 0; j369 < 3; j369++) { if (j369 === 1) continue; counter += j369; }
    var v370 = { x: 370, y: [a, b, k, lex] };
    check(v370.x === 370 && v370.y[2] === k, 'object 371');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 373');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 376'); }
    function inner377(y) { return y + counter + a; } check(inner377(1) === 1 + counter + a, 'inner 377');
    counter += 0;
    captured.push(() => counter + 379 + a + x);
    if (early === 380) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label381: { if (counter >= 0) break label381; check(false, 'label 381'); }
    try { if (counter % 3 === 1) throw new Error('t382'); log.push('n382'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j383 = 0; j383 < 3; j383++) { if (j383 === 1) continue; counter += j383; }
    var v384 = { x: 384, y: [a, b, k, lex] };
    check(v384.x === 384 && v384.y[2] === k, 'object 385');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 387');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 390'); }
    function inner391(y) { return y + counter + a; } check(inner391(1) === 1 + counter + a, 'inner 391');
    counter += 0;
    captured.push(() => counter + 393 + a + x);
    if (early === 394) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label395: { if (counter >= 0) break label395; check(false, 'label 395'); }
    try { if (counter % 3 === 0) throw new Error('t396'); log.push('n396'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j397 = 0; j397 < 3; j397++) { if (j397 === 1) continue; counter += j397; }
    var v398 = { x: 398, y: [a, b, k, lex] };
    check(v398.x === 398 && v398.y[2] === k, 'object 399');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 401');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 404'); }
    function inner405(y) { return y + counter + a; } check(inner405(1) === 1 + counter + a, 'inner 405');
    counter += 0;
    captured.push(() => counter + 407 + a + x);
    if (early === 408) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label409: { if (counter >= 0) break label409; check(false, 'label 409'); }
    try { if (counter % 3 === 2) throw new Error('t410'); log.push('n410'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j411 = 0; j411 < 3; j411++) { if (j411 === 1) continue; counter += j411; }
    var v412 = { x: 412, y: [a, b, k, lex] };
    check(v412.x === 412 && v412.y[2] === k, 'object 413');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 415');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 418'); }
    function inner419(y) { return y + counter + a; } check(inner419(1) === 1 + counter + a, 'inner 419');
    counter += 0;
    captured.push(() => counter + 421 + a + x);
    if (early === 422) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label423: { if (counter >= 0) break label423; check(false, 'label 423'); }
    try { if (counter % 3 === 1) throw new Error('t424'); log.push('n424'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j425 = 0; j425 < 3; j425++) { if (j425 === 1) continue; counter += j425; }
    var v426 = { x: 426, y: [a, b, k, lex] };
    check(v426.x === 426 && v426.y[2] === k, 'object 427');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 429');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 432'); }
    function inner433(y) { return y + counter + a; } check(inner433(1) === 1 + counter + a, 'inner 433');
    counter += 0;
    captured.push(() => counter + 435 + a + x);
    if (early === 436) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label437: { if (counter >= 0) break label437; check(false, 'label 437'); }
    try { if (counter % 3 === 0) throw new Error('t438'); log.push('n438'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j439 = 0; j439 < 3; j439++) { if (j439 === 1) continue; counter += j439; }
    var v440 = { x: 440, y: [a, b, k, lex] };
    check(v440.x === 440 && v440.y[2] === k, 'object 441');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 443');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 446'); }
    function inner447(y) { return y + counter + a; } check(inner447(1) === 1 + counter + a, 'inner 447');
    counter += 0;
    captured.push(() => counter + 449 + a + x);
    if (early === 450) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label451: { if (counter >= 0) break label451; check(false, 'label 451'); }
    try { if (counter % 3 === 2) throw new Error('t452'); log.push('n452'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j453 = 0; j453 < 3; j453++) { if (j453 === 1) continue; counter += j453; }
    var v454 = { x: 454, y: [a, b, k, lex] };
    check(v454.x === 454 && v454.y[2] === k, 'object 455');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 457');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 460'); }
    function inner461(y) { return y + counter + a; } check(inner461(1) === 1 + counter + a, 'inner 461');
    counter += 0;
    captured.push(() => counter + 463 + a + x);
    if (early === 464) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label465: { if (counter >= 0) break label465; check(false, 'label 465'); }
    try { if (counter % 3 === 1) throw new Error('t466'); log.push('n466'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j467 = 0; j467 < 3; j467++) { if (j467 === 1) continue; counter += j467; }
    var v468 = { x: 468, y: [a, b, k, lex] };
    check(v468.x === 468 && v468.y[2] === k, 'object 469');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 471');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 474'); }
    function inner475(y) { return y + counter + a; } check(inner475(1) === 1 + counter + a, 'inner 475');
    counter += 0;
    captured.push(() => counter + 477 + a + x);
    if (early === 478) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label479: { if (counter >= 0) break label479; check(false, 'label 479'); }
    try { if (counter % 3 === 0) throw new Error('t480'); log.push('n480'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j481 = 0; j481 < 3; j481++) { if (j481 === 1) continue; counter += j481; }
    var v482 = { x: 482, y: [a, b, k, lex] };
    check(v482.x === 482 && v482.y[2] === k, 'object 483');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 485');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 488'); }
    function inner489(y) { return y + counter + a; } check(inner489(1) === 1 + counter + a, 'inner 489');
    counter += 0;
    captured.push(() => counter + 491 + a + x);
    if (early === 492) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label493: { if (counter >= 0) break label493; check(false, 'label 493'); }
    try { if (counter % 3 === 2) throw new Error('t494'); log.push('n494'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j495 = 0; j495 < 3; j495++) { if (j495 === 1) continue; counter += j495; }
    var v496 = { x: 496, y: [a, b, k, lex] };
    check(v496.x === 496 && v496.y[2] === k, 'object 497');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 499');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 502'); }
    function inner503(y) { return y + counter + a; } check(inner503(1) === 1 + counter + a, 'inner 503');
    counter += 0;
    captured.push(() => counter + 505 + a + x);
    if (early === 506) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label507: { if (counter >= 0) break label507; check(false, 'label 507'); }
    try { if (counter % 3 === 1) throw new Error('t508'); log.push('n508'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j509 = 0; j509 < 3; j509++) { if (j509 === 1) continue; counter += j509; }
    var v510 = { x: 510, y: [a, b, k, lex] };
    check(v510.x === 510 && v510.y[2] === k, 'object 511');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 513');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 516'); }
    function inner517(y) { return y + counter + a; } check(inner517(1) === 1 + counter + a, 'inner 517');
    counter += 0;
    captured.push(() => counter + 519 + a + x);
    if (early === 520) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label521: { if (counter >= 0) break label521; check(false, 'label 521'); }
    try { if (counter % 3 === 0) throw new Error('t522'); log.push('n522'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j523 = 0; j523 < 3; j523++) { if (j523 === 1) continue; counter += j523; }
    var v524 = { x: 524, y: [a, b, k, lex] };
    check(v524.x === 524 && v524.y[2] === k, 'object 525');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 527');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 530'); }
    function inner531(y) { return y + counter + a; } check(inner531(1) === 1 + counter + a, 'inner 531');
    counter += 0;
    captured.push(() => counter + 533 + a + x);
    if (early === 534) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label535: { if (counter >= 0) break label535; check(false, 'label 535'); }
    try { if (counter % 3 === 2) throw new Error('t536'); log.push('n536'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j537 = 0; j537 < 3; j537++) { if (j537 === 1) continue; counter += j537; }
    var v538 = { x: 538, y: [a, b, k, lex] };
    check(v538.x === 538 && v538.y[2] === k, 'object 539');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 541');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 544'); }
    function inner545(y) { return y + counter + a; } check(inner545(1) === 1 + counter + a, 'inner 545');
    counter += 0;
    captured.push(() => counter + 547 + a + x);
    if (early === 548) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label549: { if (counter >= 0) break label549; check(false, 'label 549'); }
    try { if (counter % 3 === 1) throw new Error('t550'); log.push('n550'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j551 = 0; j551 < 3; j551++) { if (j551 === 1) continue; counter += j551; }
    var v552 = { x: 552, y: [a, b, k, lex] };
    check(v552.x === 552 && v552.y[2] === k, 'object 553');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 555');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 558'); }
    function inner559(y) { return y + counter + a; } check(inner559(1) === 1 + counter + a, 'inner 559');
    counter += 0;
    captured.push(() => counter + 561 + a + x);
    if (early === 562) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label563: { if (counter >= 0) break label563; check(false, 'label 563'); }
    try { if (counter % 3 === 0) throw new Error('t564'); log.push('n564'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j565 = 0; j565 < 3; j565++) { if (j565 === 1) continue; counter += j565; }
    var v566 = { x: 566, y: [a, b, k, lex] };
    check(v566.x === 566 && v566.y[2] === k, 'object 567');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 569');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 572'); }
    function inner573(y) { return y + counter + a; } check(inner573(1) === 1 + counter + a, 'inner 573');
    counter += 0;
    captured.push(() => counter + 575 + a + x);
    if (early === 576) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label577: { if (counter >= 0) break label577; check(false, 'label 577'); }
    try { if (counter % 3 === 2) throw new Error('t578'); log.push('n578'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j579 = 0; j579 < 3; j579++) { if (j579 === 1) continue; counter += j579; }
    var v580 = { x: 580, y: [a, b, k, lex] };
    check(v580.x === 580 && v580.y[2] === k, 'object 581');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 583');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 586'); }
    function inner587(y) { return y + counter + a; } check(inner587(1) === 1 + counter + a, 'inner 587');
    counter += 0;
    captured.push(() => counter + 589 + a + x);
    if (early === 590) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label591: { if (counter >= 0) break label591; check(false, 'label 591'); }
    try { if (counter % 3 === 1) throw new Error('t592'); log.push('n592'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j593 = 0; j593 < 3; j593++) { if (j593 === 1) continue; counter += j593; }
    var v594 = { x: 594, y: [a, b, k, lex] };
    check(v594.x === 594 && v594.y[2] === k, 'object 595');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 597');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 600'); }
    function inner601(y) { return y + counter + a; } check(inner601(1) === 1 + counter + a, 'inner 601');
    counter += 0;
    captured.push(() => counter + 603 + a + x);
    if (early === 604) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label605: { if (counter >= 0) break label605; check(false, 'label 605'); }
    try { if (counter % 3 === 0) throw new Error('t606'); log.push('n606'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j607 = 0; j607 < 3; j607++) { if (j607 === 1) continue; counter += j607; }
    var v608 = { x: 608, y: [a, b, k, lex] };
    check(v608.x === 608 && v608.y[2] === k, 'object 609');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 611');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 614'); }
    function inner615(y) { return y + counter + a; } check(inner615(1) === 1 + counter + a, 'inner 615');
    counter += 0;
    captured.push(() => counter + 617 + a + x);
    if (early === 618) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label619: { if (counter >= 0) break label619; check(false, 'label 619'); }
    try { if (counter % 3 === 2) throw new Error('t620'); log.push('n620'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j621 = 0; j621 < 3; j621++) { if (j621 === 1) continue; counter += j621; }
    var v622 = { x: 622, y: [a, b, k, lex] };
    check(v622.x === 622 && v622.y[2] === k, 'object 623');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 625');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 628'); }
    function inner629(y) { return y + counter + a; } check(inner629(1) === 1 + counter + a, 'inner 629');
    counter += 0;
    captured.push(() => counter + 631 + a + x);
    if (early === 632) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label633: { if (counter >= 0) break label633; check(false, 'label 633'); }
    try { if (counter % 3 === 1) throw new Error('t634'); log.push('n634'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j635 = 0; j635 < 3; j635++) { if (j635 === 1) continue; counter += j635; }
    var v636 = { x: 636, y: [a, b, k, lex] };
    check(v636.x === 636 && v636.y[2] === k, 'object 637');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 639');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 642'); }
    function inner643(y) { return y + counter + a; } check(inner643(1) === 1 + counter + a, 'inner 643');
    counter += 0;
    captured.push(() => counter + 645 + a + x);
    if (early === 646) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label647: { if (counter >= 0) break label647; check(false, 'label 647'); }
    try { if (counter % 3 === 0) throw new Error('t648'); log.push('n648'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j649 = 0; j649 < 3; j649++) { if (j649 === 1) continue; counter += j649; }
    var v650 = { x: 650, y: [a, b, k, lex] };
    check(v650.x === 650 && v650.y[2] === k, 'object 651');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 653');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 656'); }
    function inner657(y) { return y + counter + a; } check(inner657(1) === 1 + counter + a, 'inner 657');
    counter += 0;
    captured.push(() => counter + 659 + a + x);
    if (early === 660) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label661: { if (counter >= 0) break label661; check(false, 'label 661'); }
    try { if (counter % 3 === 2) throw new Error('t662'); log.push('n662'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j663 = 0; j663 < 3; j663++) { if (j663 === 1) continue; counter += j663; }
    var v664 = { x: 664, y: [a, b, k, lex] };
    check(v664.x === 664 && v664.y[2] === k, 'object 665');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 667');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 670'); }
    function inner671(y) { return y + counter + a; } check(inner671(1) === 1 + counter + a, 'inner 671');
    counter += 0;
    captured.push(() => counter + 673 + a + x);
    if (early === 674) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label675: { if (counter >= 0) break label675; check(false, 'label 675'); }
    try { if (counter % 3 === 1) throw new Error('t676'); log.push('n676'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j677 = 0; j677 < 3; j677++) { if (j677 === 1) continue; counter += j677; }
    var v678 = { x: 678, y: [a, b, k, lex] };
    check(v678.x === 678 && v678.y[2] === k, 'object 679');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 681');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 684'); }
    function inner685(y) { return y + counter + a; } check(inner685(1) === 1 + counter + a, 'inner 685');
    counter += 0;
    captured.push(() => counter + 687 + a + x);
    if (early === 688) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label689: { if (counter >= 0) break label689; check(false, 'label 689'); }
    try { if (counter % 3 === 0) throw new Error('t690'); log.push('n690'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j691 = 0; j691 < 3; j691++) { if (j691 === 1) continue; counter += j691; }
    var v692 = { x: 692, y: [a, b, k, lex] };
    check(v692.x === 692 && v692.y[2] === k, 'object 693');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 695');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 698'); }
    function inner699(y) { return y + counter + a; } check(inner699(1) === 1 + counter + a, 'inner 699');
    counter += 0;
    captured.push(() => counter + 701 + a + x);
    if (early === 702) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label703: { if (counter >= 0) break label703; check(false, 'label 703'); }
    try { if (counter % 3 === 2) throw new Error('t704'); log.push('n704'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j705 = 0; j705 < 3; j705++) { if (j705 === 1) continue; counter += j705; }
    var v706 = { x: 706, y: [a, b, k, lex] };
    check(v706.x === 706 && v706.y[2] === k, 'object 707');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 709');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 712'); }
    function inner713(y) { return y + counter + a; } check(inner713(1) === 1 + counter + a, 'inner 713');
    counter += 0;
    captured.push(() => counter + 715 + a + x);
    if (early === 716) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label717: { if (counter >= 0) break label717; check(false, 'label 717'); }
    try { if (counter % 3 === 1) throw new Error('t718'); log.push('n718'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j719 = 0; j719 < 3; j719++) { if (j719 === 1) continue; counter += j719; }
    var v720 = { x: 720, y: [a, b, k, lex] };
    check(v720.x === 720 && v720.y[2] === k, 'object 721');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 723');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 726'); }
    function inner727(y) { return y + counter + a; } check(inner727(1) === 1 + counter + a, 'inner 727');
    counter += 0;
    captured.push(() => counter + 729 + a + x);
    if (early === 730) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label731: { if (counter >= 0) break label731; check(false, 'label 731'); }
    try { if (counter % 3 === 0) throw new Error('t732'); log.push('n732'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j733 = 0; j733 < 3; j733++) { if (j733 === 1) continue; counter += j733; }
    var v734 = { x: 734, y: [a, b, k, lex] };
    check(v734.x === 734 && v734.y[2] === k, 'object 735');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 737');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 740'); }
    function inner741(y) { return y + counter + a; } check(inner741(1) === 1 + counter + a, 'inner 741');
    counter += 0;
    captured.push(() => counter + 743 + a + x);
    if (early === 744) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label745: { if (counter >= 0) break label745; check(false, 'label 745'); }
    try { if (counter % 3 === 2) throw new Error('t746'); log.push('n746'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j747 = 0; j747 < 3; j747++) { if (j747 === 1) continue; counter += j747; }
    var v748 = { x: 748, y: [a, b, k, lex] };
    check(v748.x === 748 && v748.y[2] === k, 'object 749');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 751');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 754'); }
    function inner755(y) { return y + counter + a; } check(inner755(1) === 1 + counter + a, 'inner 755');
    counter += 0;
    captured.push(() => counter + 757 + a + x);
    if (early === 758) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label759: { if (counter >= 0) break label759; check(false, 'label 759'); }
    try { if (counter % 3 === 1) throw new Error('t760'); log.push('n760'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j761 = 0; j761 < 3; j761++) { if (j761 === 1) continue; counter += j761; }
    var v762 = { x: 762, y: [a, b, k, lex] };
    check(v762.x === 762 && v762.y[2] === k, 'object 763');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 765');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 768'); }
    function inner769(y) { return y + counter + a; } check(inner769(1) === 1 + counter + a, 'inner 769');
    counter += 0;
    captured.push(() => counter + 771 + a + x);
    if (early === 772) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label773: { if (counter >= 0) break label773; check(false, 'label 773'); }
    try { if (counter % 3 === 0) throw new Error('t774'); log.push('n774'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j775 = 0; j775 < 3; j775++) { if (j775 === 1) continue; counter += j775; }
    var v776 = { x: 776, y: [a, b, k, lex] };
    check(v776.x === 776 && v776.y[2] === k, 'object 777');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 779');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 782'); }
    function inner783(y) { return y + counter + a; } check(inner783(1) === 1 + counter + a, 'inner 783');
    counter += 0;
    captured.push(() => counter + 785 + a + x);
    if (early === 786) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label787: { if (counter >= 0) break label787; check(false, 'label 787'); }
    try { if (counter % 3 === 2) throw new Error('t788'); log.push('n788'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j789 = 0; j789 < 3; j789++) { if (j789 === 1) continue; counter += j789; }
    var v790 = { x: 790, y: [a, b, k, lex] };
    check(v790.x === 790 && v790.y[2] === k, 'object 791');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 793');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 796'); }
    function inner797(y) { return y + counter + a; } check(inner797(1) === 1 + counter + a, 'inner 797');
    counter += 0;
    captured.push(() => counter + 799 + a + x);
    if (early === 800) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label801: { if (counter >= 0) break label801; check(false, 'label 801'); }
    try { if (counter % 3 === 1) throw new Error('t802'); log.push('n802'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j803 = 0; j803 < 3; j803++) { if (j803 === 1) continue; counter += j803; }
    var v804 = { x: 804, y: [a, b, k, lex] };
    check(v804.x === 804 && v804.y[2] === k, 'object 805');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 807');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 810'); }
    function inner811(y) { return y + counter + a; } check(inner811(1) === 1 + counter + a, 'inner 811');
    counter += 0;
    captured.push(() => counter + 813 + a + x);
    if (early === 814) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label815: { if (counter >= 0) break label815; check(false, 'label 815'); }
    try { if (counter % 3 === 0) throw new Error('t816'); log.push('n816'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j817 = 0; j817 < 3; j817++) { if (j817 === 1) continue; counter += j817; }
    var v818 = { x: 818, y: [a, b, k, lex] };
    check(v818.x === 818 && v818.y[2] === k, 'object 819');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 821');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 824'); }
    function inner825(y) { return y + counter + a; } check(inner825(1) === 1 + counter + a, 'inner 825');
    counter += 0;
    captured.push(() => counter + 827 + a + x);
    if (early === 828) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label829: { if (counter >= 0) break label829; check(false, 'label 829'); }
    try { if (counter % 3 === 2) throw new Error('t830'); log.push('n830'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j831 = 0; j831 < 3; j831++) { if (j831 === 1) continue; counter += j831; }
    var v832 = { x: 832, y: [a, b, k, lex] };
    check(v832.x === 832 && v832.y[2] === k, 'object 833');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 835');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 838'); }
    function inner839(y) { return y + counter + a; } check(inner839(1) === 1 + counter + a, 'inner 839');
    counter += 0;
    captured.push(() => counter + 841 + a + x);
    if (early === 842) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label843: { if (counter >= 0) break label843; check(false, 'label 843'); }
    try { if (counter % 3 === 1) throw new Error('t844'); log.push('n844'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j845 = 0; j845 < 3; j845++) { if (j845 === 1) continue; counter += j845; }
    var v846 = { x: 846, y: [a, b, k, lex] };
    check(v846.x === 846 && v846.y[2] === k, 'object 847');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 849');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 852'); }
    function inner853(y) { return y + counter + a; } check(inner853(1) === 1 + counter + a, 'inner 853');
    counter += 0;
    captured.push(() => counter + 855 + a + x);
    if (early === 856) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label857: { if (counter >= 0) break label857; check(false, 'label 857'); }
    try { if (counter % 3 === 0) throw new Error('t858'); log.push('n858'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j859 = 0; j859 < 3; j859++) { if (j859 === 1) continue; counter += j859; }
    var v860 = { x: 860, y: [a, b, k, lex] };
    check(v860.x === 860 && v860.y[2] === k, 'object 861');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 863');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 866'); }
    function inner867(y) { return y + counter + a; } check(inner867(1) === 1 + counter + a, 'inner 867');
    counter += 0;
    captured.push(() => counter + 869 + a + x);
    if (early === 870) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label871: { if (counter >= 0) break label871; check(false, 'label 871'); }
    try { if (counter % 3 === 2) throw new Error('t872'); log.push('n872'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j873 = 0; j873 < 3; j873++) { if (j873 === 1) continue; counter += j873; }
    var v874 = { x: 874, y: [a, b, k, lex] };
    check(v874.x === 874 && v874.y[2] === k, 'object 875');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 877');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 880'); }
    function inner881(y) { return y + counter + a; } check(inner881(1) === 1 + counter + a, 'inner 881');
    counter += 0;
    captured.push(() => counter + 883 + a + x);
    if (early === 884) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label885: { if (counter >= 0) break label885; check(false, 'label 885'); }
    try { if (counter % 3 === 1) throw new Error('t886'); log.push('n886'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j887 = 0; j887 < 3; j887++) { if (j887 === 1) continue; counter += j887; }
    var v888 = { x: 888, y: [a, b, k, lex] };
    check(v888.x === 888 && v888.y[2] === k, 'object 889');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 891');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 894'); }
    function inner895(y) { return y + counter + a; } check(inner895(1) === 1 + counter + a, 'inner 895');
    counter += 0;
    captured.push(() => counter + 897 + a + x);
    if (early === 898) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label899: { if (counter >= 0) break label899; check(false, 'label 899'); }
    try { if (counter % 3 === 0) throw new Error('t900'); log.push('n900'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j901 = 0; j901 < 3; j901++) { if (j901 === 1) continue; counter += j901; }
    var v902 = { x: 902, y: [a, b, k, lex] };
    check(v902.x === 902 && v902.y[2] === k, 'object 903');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 905');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 908'); }
    function inner909(y) { return y + counter + a; } check(inner909(1) === 1 + counter + a, 'inner 909');
    counter += 0;
    captured.push(() => counter + 911 + a + x);
    if (early === 912) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label913: { if (counter >= 0) break label913; check(false, 'label 913'); }
    try { if (counter % 3 === 2) throw new Error('t914'); log.push('n914'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j915 = 0; j915 < 3; j915++) { if (j915 === 1) continue; counter += j915; }
    var v916 = { x: 916, y: [a, b, k, lex] };
    check(v916.x === 916 && v916.y[2] === k, 'object 917');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 919');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 922'); }
    function inner923(y) { return y + counter + a; } check(inner923(1) === 1 + counter + a, 'inner 923');
    counter += 0;
    captured.push(() => counter + 925 + a + x);
    if (early === 926) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label927: { if (counter >= 0) break label927; check(false, 'label 927'); }
    try { if (counter % 3 === 1) throw new Error('t928'); log.push('n928'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j929 = 0; j929 < 3; j929++) { if (j929 === 1) continue; counter += j929; }
    var v930 = { x: 930, y: [a, b, k, lex] };
    check(v930.x === 930 && v930.y[2] === k, 'object 931');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 933');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 936'); }
    function inner937(y) { return y + counter + a; } check(inner937(1) === 1 + counter + a, 'inner 937');
    counter += 0;
    captured.push(() => counter + 939 + a + x);
    if (early === 940) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label941: { if (counter >= 0) break label941; check(false, 'label 941'); }
    try { if (counter % 3 === 0) throw new Error('t942'); log.push('n942'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j943 = 0; j943 < 3; j943++) { if (j943 === 1) continue; counter += j943; }
    var v944 = { x: 944, y: [a, b, k, lex] };
    check(v944.x === 944 && v944.y[2] === k, 'object 945');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 947');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 950'); }
    function inner951(y) { return y + counter + a; } check(inner951(1) === 1 + counter + a, 'inner 951');
    counter += 0;
    captured.push(() => counter + 953 + a + x);
    if (early === 954) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label955: { if (counter >= 0) break label955; check(false, 'label 955'); }
    try { if (counter % 3 === 2) throw new Error('t956'); log.push('n956'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j957 = 0; j957 < 3; j957++) { if (j957 === 1) continue; counter += j957; }
    var v958 = { x: 958, y: [a, b, k, lex] };
    check(v958.x === 958 && v958.y[2] === k, 'object 959');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 961');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 964'); }
    function inner965(y) { return y + counter + a; } check(inner965(1) === 1 + counter + a, 'inner 965');
    counter += 0;
    captured.push(() => counter + 967 + a + x);
    if (early === 968) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label969: { if (counter >= 0) break label969; check(false, 'label 969'); }
    try { if (counter % 3 === 1) throw new Error('t970'); log.push('n970'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j971 = 0; j971 < 3; j971++) { if (j971 === 1) continue; counter += j971; }
    var v972 = { x: 972, y: [a, b, k, lex] };
    check(v972.x === 972 && v972.y[2] === k, 'object 973');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 975');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 978'); }
    function inner979(y) { return y + counter + a; } check(inner979(1) === 1 + counter + a, 'inner 979');
    counter += 0;
    captured.push(() => counter + 981 + a + x);
    if (early === 982) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label983: { if (counter >= 0) break label983; check(false, 'label 983'); }
    try { if (counter % 3 === 0) throw new Error('t984'); log.push('n984'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j985 = 0; j985 < 3; j985++) { if (j985 === 1) continue; counter += j985; }
    var v986 = { x: 986, y: [a, b, k, lex] };
    check(v986.x === 986 && v986.y[2] === k, 'object 987');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 989');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 992'); }
    function inner993(y) { return y + counter + a; } check(inner993(1) === 1 + counter + a, 'inner 993');
    counter += 0;
    captured.push(() => counter + 995 + a + x);
    if (early === 996) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label997: { if (counter >= 0) break label997; check(false, 'label 997'); }
    try { if (counter % 3 === 2) throw new Error('t998'); log.push('n998'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j999 = 0; j999 < 3; j999++) { if (j999 === 1) continue; counter += j999; }
    var v1000 = { x: 1000, y: [a, b, k, lex] };
    check(v1000.x === 1000 && v1000.y[2] === k, 'object 1001');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1003');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 1006'); }
    function inner1007(y) { return y + counter + a; } check(inner1007(1) === 1 + counter + a, 'inner 1007');
    counter += 0;
    captured.push(() => counter + 1009 + a + x);
    if (early === 1010) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1011: { if (counter >= 0) break label1011; check(false, 'label 1011'); }
    try { if (counter % 3 === 1) throw new Error('t1012'); log.push('n1012'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1013 = 0; j1013 < 3; j1013++) { if (j1013 === 1) continue; counter += j1013; }
    var v1014 = { x: 1014, y: [a, b, k, lex] };
    check(v1014.x === 1014 && v1014.y[2] === k, 'object 1015');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1017');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 1020'); }
    function inner1021(y) { return y + counter + a; } check(inner1021(1) === 1 + counter + a, 'inner 1021');
    counter += 0;
    captured.push(() => counter + 1023 + a + x);
    if (early === 1024) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1025: { if (counter >= 0) break label1025; check(false, 'label 1025'); }
    try { if (counter % 3 === 0) throw new Error('t1026'); log.push('n1026'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1027 = 0; j1027 < 3; j1027++) { if (j1027 === 1) continue; counter += j1027; }
    var v1028 = { x: 1028, y: [a, b, k, lex] };
    check(v1028.x === 1028 && v1028.y[2] === k, 'object 1029');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1031');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 1034'); }
    function inner1035(y) { return y + counter + a; } check(inner1035(1) === 1 + counter + a, 'inner 1035');
    counter += 0;
    captured.push(() => counter + 1037 + a + x);
    if (early === 1038) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1039: { if (counter >= 0) break label1039; check(false, 'label 1039'); }
    try { if (counter % 3 === 2) throw new Error('t1040'); log.push('n1040'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1041 = 0; j1041 < 3; j1041++) { if (j1041 === 1) continue; counter += j1041; }
    var v1042 = { x: 1042, y: [a, b, k, lex] };
    check(v1042.x === 1042 && v1042.y[2] === k, 'object 1043');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1045');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 1048'); }
    function inner1049(y) { return y + counter + a; } check(inner1049(1) === 1 + counter + a, 'inner 1049');
    counter += 0;
    captured.push(() => counter + 1051 + a + x);
    if (early === 1052) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1053: { if (counter >= 0) break label1053; check(false, 'label 1053'); }
    try { if (counter % 3 === 1) throw new Error('t1054'); log.push('n1054'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1055 = 0; j1055 < 3; j1055++) { if (j1055 === 1) continue; counter += j1055; }
    var v1056 = { x: 1056, y: [a, b, k, lex] };
    check(v1056.x === 1056 && v1056.y[2] === k, 'object 1057');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1059');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 1062'); }
    function inner1063(y) { return y + counter + a; } check(inner1063(1) === 1 + counter + a, 'inner 1063');
    counter += 0;
    captured.push(() => counter + 1065 + a + x);
    if (early === 1066) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1067: { if (counter >= 0) break label1067; check(false, 'label 1067'); }
    try { if (counter % 3 === 0) throw new Error('t1068'); log.push('n1068'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1069 = 0; j1069 < 3; j1069++) { if (j1069 === 1) continue; counter += j1069; }
    var v1070 = { x: 1070, y: [a, b, k, lex] };
    check(v1070.x === 1070 && v1070.y[2] === k, 'object 1071');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1073');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 1076'); }
    function inner1077(y) { return y + counter + a; } check(inner1077(1) === 1 + counter + a, 'inner 1077');
    counter += 0;
    captured.push(() => counter + 1079 + a + x);
    if (early === 1080) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1081: { if (counter >= 0) break label1081; check(false, 'label 1081'); }
    try { if (counter % 3 === 2) throw new Error('t1082'); log.push('n1082'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1083 = 0; j1083 < 3; j1083++) { if (j1083 === 1) continue; counter += j1083; }
    var v1084 = { x: 1084, y: [a, b, k, lex] };
    check(v1084.x === 1084 && v1084.y[2] === k, 'object 1085');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1087');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 1090'); }
    function inner1091(y) { return y + counter + a; } check(inner1091(1) === 1 + counter + a, 'inner 1091');
    counter += 0;
    captured.push(() => counter + 1093 + a + x);
    if (early === 1094) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1095: { if (counter >= 0) break label1095; check(false, 'label 1095'); }
    try { if (counter % 3 === 1) throw new Error('t1096'); log.push('n1096'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1097 = 0; j1097 < 3; j1097++) { if (j1097 === 1) continue; counter += j1097; }
    var v1098 = { x: 1098, y: [a, b, k, lex] };
    check(v1098.x === 1098 && v1098.y[2] === k, 'object 1099');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1101');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 1104'); }
    function inner1105(y) { return y + counter + a; } check(inner1105(1) === 1 + counter + a, 'inner 1105');
    counter += 0;
    captured.push(() => counter + 1107 + a + x);
    if (early === 1108) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1109: { if (counter >= 0) break label1109; check(false, 'label 1109'); }
    try { if (counter % 3 === 0) throw new Error('t1110'); log.push('n1110'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1111 = 0; j1111 < 3; j1111++) { if (j1111 === 1) continue; counter += j1111; }
    var v1112 = { x: 1112, y: [a, b, k, lex] };
    check(v1112.x === 1112 && v1112.y[2] === k, 'object 1113');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1115');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 1118'); }
    function inner1119(y) { return y + counter + a; } check(inner1119(1) === 1 + counter + a, 'inner 1119');
    counter += 0;
    captured.push(() => counter + 1121 + a + x);
    if (early === 1122) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1123: { if (counter >= 0) break label1123; check(false, 'label 1123'); }
    try { if (counter % 3 === 2) throw new Error('t1124'); log.push('n1124'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1125 = 0; j1125 < 3; j1125++) { if (j1125 === 1) continue; counter += j1125; }
    var v1126 = { x: 1126, y: [a, b, k, lex] };
    check(v1126.x === 1126 && v1126.y[2] === k, 'object 1127');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1129');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 1132'); }
    function inner1133(y) { return y + counter + a; } check(inner1133(1) === 1 + counter + a, 'inner 1133');
    counter += 0;
    captured.push(() => counter + 1135 + a + x);
    if (early === 1136) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1137: { if (counter >= 0) break label1137; check(false, 'label 1137'); }
    try { if (counter % 3 === 1) throw new Error('t1138'); log.push('n1138'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1139 = 0; j1139 < 3; j1139++) { if (j1139 === 1) continue; counter += j1139; }
    var v1140 = { x: 1140, y: [a, b, k, lex] };
    check(v1140.x === 1140 && v1140.y[2] === k, 'object 1141');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1143');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 1146'); }
    function inner1147(y) { return y + counter + a; } check(inner1147(1) === 1 + counter + a, 'inner 1147');
    counter += 0;
    captured.push(() => counter + 1149 + a + x);
    if (early === 1150) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1151: { if (counter >= 0) break label1151; check(false, 'label 1151'); }
    try { if (counter % 3 === 0) throw new Error('t1152'); log.push('n1152'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1153 = 0; j1153 < 3; j1153++) { if (j1153 === 1) continue; counter += j1153; }
    var v1154 = { x: 1154, y: [a, b, k, lex] };
    check(v1154.x === 1154 && v1154.y[2] === k, 'object 1155');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1157');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 1160'); }
    function inner1161(y) { return y + counter + a; } check(inner1161(1) === 1 + counter + a, 'inner 1161');
    counter += 0;
    captured.push(() => counter + 1163 + a + x);
    if (early === 1164) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1165: { if (counter >= 0) break label1165; check(false, 'label 1165'); }
    try { if (counter % 3 === 2) throw new Error('t1166'); log.push('n1166'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1167 = 0; j1167 < 3; j1167++) { if (j1167 === 1) continue; counter += j1167; }
    var v1168 = { x: 1168, y: [a, b, k, lex] };
    check(v1168.x === 1168 && v1168.y[2] === k, 'object 1169');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1171');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 1174'); }
    function inner1175(y) { return y + counter + a; } check(inner1175(1) === 1 + counter + a, 'inner 1175');
    counter += 0;
    captured.push(() => counter + 1177 + a + x);
    if (early === 1178) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1179: { if (counter >= 0) break label1179; check(false, 'label 1179'); }
    try { if (counter % 3 === 1) throw new Error('t1180'); log.push('n1180'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1181 = 0; j1181 < 3; j1181++) { if (j1181 === 1) continue; counter += j1181; }
    var v1182 = { x: 1182, y: [a, b, k, lex] };
    check(v1182.x === 1182 && v1182.y[2] === k, 'object 1183');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1185');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 1188'); }
    function inner1189(y) { return y + counter + a; } check(inner1189(1) === 1 + counter + a, 'inner 1189');
    counter += 0;
    captured.push(() => counter + 1191 + a + x);
    if (early === 1192) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1193: { if (counter >= 0) break label1193; check(false, 'label 1193'); }
    try { if (counter % 3 === 0) throw new Error('t1194'); log.push('n1194'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1195 = 0; j1195 < 3; j1195++) { if (j1195 === 1) continue; counter += j1195; }
    var v1196 = { x: 1196, y: [a, b, k, lex] };
    check(v1196.x === 1196 && v1196.y[2] === k, 'object 1197');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1199');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 1202'); }
    function inner1203(y) { return y + counter + a; } check(inner1203(1) === 1 + counter + a, 'inner 1203');
    counter += 0;
    captured.push(() => counter + 1205 + a + x);
    if (early === 1206) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1207: { if (counter >= 0) break label1207; check(false, 'label 1207'); }
    try { if (counter % 3 === 2) throw new Error('t1208'); log.push('n1208'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1209 = 0; j1209 < 3; j1209++) { if (j1209 === 1) continue; counter += j1209; }
    var v1210 = { x: 1210, y: [a, b, k, lex] };
    check(v1210.x === 1210 && v1210.y[2] === k, 'object 1211');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1213');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 1216'); }
    function inner1217(y) { return y + counter + a; } check(inner1217(1) === 1 + counter + a, 'inner 1217');
    counter += 0;
    captured.push(() => counter + 1219 + a + x);
    if (early === 1220) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1221: { if (counter >= 0) break label1221; check(false, 'label 1221'); }
    try { if (counter % 3 === 1) throw new Error('t1222'); log.push('n1222'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1223 = 0; j1223 < 3; j1223++) { if (j1223 === 1) continue; counter += j1223; }
    var v1224 = { x: 1224, y: [a, b, k, lex] };
    check(v1224.x === 1224 && v1224.y[2] === k, 'object 1225');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1227');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 1230'); }
    function inner1231(y) { return y + counter + a; } check(inner1231(1) === 1 + counter + a, 'inner 1231');
    counter += 0;
    captured.push(() => counter + 1233 + a + x);
    if (early === 1234) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1235: { if (counter >= 0) break label1235; check(false, 'label 1235'); }
    try { if (counter % 3 === 0) throw new Error('t1236'); log.push('n1236'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1237 = 0; j1237 < 3; j1237++) { if (j1237 === 1) continue; counter += j1237; }
    var v1238 = { x: 1238, y: [a, b, k, lex] };
    check(v1238.x === 1238 && v1238.y[2] === k, 'object 1239');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1241');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 1244'); }
    function inner1245(y) { return y + counter + a; } check(inner1245(1) === 1 + counter + a, 'inner 1245');
    counter += 0;
    captured.push(() => counter + 1247 + a + x);
    if (early === 1248) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1249: { if (counter >= 0) break label1249; check(false, 'label 1249'); }
    try { if (counter % 3 === 2) throw new Error('t1250'); log.push('n1250'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1251 = 0; j1251 < 3; j1251++) { if (j1251 === 1) continue; counter += j1251; }
    var v1252 = { x: 1252, y: [a, b, k, lex] };
    check(v1252.x === 1252 && v1252.y[2] === k, 'object 1253');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1255');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 1258'); }
    function inner1259(y) { return y + counter + a; } check(inner1259(1) === 1 + counter + a, 'inner 1259');
    counter += 0;
    captured.push(() => counter + 1261 + a + x);
    if (early === 1262) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1263: { if (counter >= 0) break label1263; check(false, 'label 1263'); }
    try { if (counter % 3 === 1) throw new Error('t1264'); log.push('n1264'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1265 = 0; j1265 < 3; j1265++) { if (j1265 === 1) continue; counter += j1265; }
    var v1266 = { x: 1266, y: [a, b, k, lex] };
    check(v1266.x === 1266 && v1266.y[2] === k, 'object 1267');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1269');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 1272'); }
    function inner1273(y) { return y + counter + a; } check(inner1273(1) === 1 + counter + a, 'inner 1273');
    counter += 0;
    captured.push(() => counter + 1275 + a + x);
    if (early === 1276) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1277: { if (counter >= 0) break label1277; check(false, 'label 1277'); }
    try { if (counter % 3 === 0) throw new Error('t1278'); log.push('n1278'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1279 = 0; j1279 < 3; j1279++) { if (j1279 === 1) continue; counter += j1279; }
    var v1280 = { x: 1280, y: [a, b, k, lex] };
    check(v1280.x === 1280 && v1280.y[2] === k, 'object 1281');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1283');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 1286'); }
    function inner1287(y) { return y + counter + a; } check(inner1287(1) === 1 + counter + a, 'inner 1287');
    counter += 0;
    captured.push(() => counter + 1289 + a + x);
    if (early === 1290) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1291: { if (counter >= 0) break label1291; check(false, 'label 1291'); }
    try { if (counter % 3 === 2) throw new Error('t1292'); log.push('n1292'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1293 = 0; j1293 < 3; j1293++) { if (j1293 === 1) continue; counter += j1293; }
    var v1294 = { x: 1294, y: [a, b, k, lex] };
    check(v1294.x === 1294 && v1294.y[2] === k, 'object 1295');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1297');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 1300'); }
    function inner1301(y) { return y + counter + a; } check(inner1301(1) === 1 + counter + a, 'inner 1301');
    counter += 0;
    captured.push(() => counter + 1303 + a + x);
    if (early === 1304) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1305: { if (counter >= 0) break label1305; check(false, 'label 1305'); }
    try { if (counter % 3 === 1) throw new Error('t1306'); log.push('n1306'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1307 = 0; j1307 < 3; j1307++) { if (j1307 === 1) continue; counter += j1307; }
    var v1308 = { x: 1308, y: [a, b, k, lex] };
    check(v1308.x === 1308 && v1308.y[2] === k, 'object 1309');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1311');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 1314'); }
    function inner1315(y) { return y + counter + a; } check(inner1315(1) === 1 + counter + a, 'inner 1315');
    counter += 0;
    captured.push(() => counter + 1317 + a + x);
    if (early === 1318) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1319: { if (counter >= 0) break label1319; check(false, 'label 1319'); }
    try { if (counter % 3 === 0) throw new Error('t1320'); log.push('n1320'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1321 = 0; j1321 < 3; j1321++) { if (j1321 === 1) continue; counter += j1321; }
    var v1322 = { x: 1322, y: [a, b, k, lex] };
    check(v1322.x === 1322 && v1322.y[2] === k, 'object 1323');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1325');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 1328'); }
    function inner1329(y) { return y + counter + a; } check(inner1329(1) === 1 + counter + a, 'inner 1329');
    counter += 0;
    captured.push(() => counter + 1331 + a + x);
    if (early === 1332) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1333: { if (counter >= 0) break label1333; check(false, 'label 1333'); }
    try { if (counter % 3 === 2) throw new Error('t1334'); log.push('n1334'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1335 = 0; j1335 < 3; j1335++) { if (j1335 === 1) continue; counter += j1335; }
    var v1336 = { x: 1336, y: [a, b, k, lex] };
    check(v1336.x === 1336 && v1336.y[2] === k, 'object 1337');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1339');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '1';
    if (a === -1) { throw new TypeError('thrown 1342'); }
    function inner1343(y) { return y + counter + a; } check(inner1343(1) === 1 + counter + a, 'inner 1343');
    counter += 0;
    captured.push(() => counter + 1345 + a + x);
    if (early === 1346) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1347: { if (counter >= 0) break label1347; check(false, 'label 1347'); }
    try { if (counter % 3 === 1) throw new Error('t1348'); log.push('n1348'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1349 = 0; j1349 < 3; j1349++) { if (j1349 === 1) continue; counter += j1349; }
    var v1350 = { x: 1350, y: [a, b, k, lex] };
    check(v1350.x === 1350 && v1350.y[2] === k, 'object 1351');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1353');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '5';
    if (a === -1) { throw new TypeError('thrown 1356'); }
    function inner1357(y) { return y + counter + a; } check(inner1357(1) === 1 + counter + a, 'inner 1357');
    counter += 0;
    captured.push(() => counter + 1359 + a + x);
    if (early === 1360) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1361: { if (counter >= 0) break label1361; check(false, 'label 1361'); }
    try { if (counter % 3 === 0) throw new Error('t1362'); log.push('n1362'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1363 = 0; j1363 < 3; j1363++) { if (j1363 === 1) continue; counter += j1363; }
    var v1364 = { x: 1364, y: [a, b, k, lex] };
    check(v1364.x === 1364 && v1364.y[2] === k, 'object 1365');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1367');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '9';
    if (a === -1) { throw new TypeError('thrown 1370'); }
    function inner1371(y) { return y + counter + a; } check(inner1371(1) === 1 + counter + a, 'inner 1371');
    counter += 0;
    captured.push(() => counter + 1373 + a + x);
    if (early === 1374) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1375: { if (counter >= 0) break label1375; check(false, 'label 1375'); }
    try { if (counter % 3 === 2) throw new Error('t1376'); log.push('n1376'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1377 = 0; j1377 < 3; j1377++) { if (j1377 === 1) continue; counter += j1377; }
    var v1378 = { x: 1378, y: [a, b, k, lex] };
    check(v1378.x === 1378 && v1378.y[2] === k, 'object 1379');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1381');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '3';
    if (a === -1) { throw new TypeError('thrown 1384'); }
    function inner1385(y) { return y + counter + a; } check(inner1385(1) === 1 + counter + a, 'inner 1385');
    counter += 0;
    captured.push(() => counter + 1387 + a + x);
    if (early === 1388) return 'early ' + counter + ' ' + arguments.length + ' ' + (arguments === outerArguments);
    label1389: { if (counter >= 0) break label1389; check(false, 'label 1389'); }
    try { if (counter % 3 === 1) throw new Error('t1390'); log.push('n1390'); } catch (e) { log.push(e.message); } finally { counter++; }
    for (var j1391 = 0; j1391 < 3; j1391++) { if (j1391 === 1) continue; counter += j1391; }
    var v1392 = { x: 1392, y: [a, b, k, lex] };
    check(v1392.x === 1392 && v1392.y[2] === k, 'object 1393');
    switch (counter % 4) { case 0: counter += 1; break; case 1: counter += 2; default: counter += 3; }
    check(self === this && target === new.target, 'this and new.target 1395');
    b = b + 1;
    lex = lex.length > 20 ? 'lex' : lex + '7';
    if (a === -1) { throw new TypeError('thrown 1398'); }
    function inner1399(y) { return y + counter + a; } check(inner1399(1) === 1 + counter + a, 'inner 1399');
    let lateLet = 'late';
    check(read() === 'late', 'closure sees initialized let');
    var later = 1;
    function hoisted() { return 42; }
    return [counter, b, lex, captured.length, captured[3](), arguments.length, log.length].join(',');
  };
  this.result = arrow(7);
}
var first = new Outer(1, 2).result;
var second = Outer.call(log, 3, 4) === undefined && 'called';
check(first !== second, 'calls differ');
print(first);
print(second);
print(new Outer(5, 6, 2).result);
print(new Outer(5, 6, 702).result);
try { new Outer(-1, 0); check(false, 'no throw'); } catch (e) { print(e.constructor.name + ' ' + e.message); }
print(log.length);
