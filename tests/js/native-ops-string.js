function check(a, b, label) { if (!Object.is(a, b)) throw new Error(label + ': ' + String(a) + ' != ' + String(b)); }
function scan(text, at) {
  let sum = 0, points = 0, chars = '';
  for (let i = 0; i < 3; i++) { sum += text.charCodeAt(at); chars += text.charAt(at); points += text.codePointAt(at); }
  return [sum, chars, points];
}
function boxed(text, at) {
  let result = [];
  for (let i = 0; i < 3; i++) { let code = text.charCodeAt(at); if (code < 128) result.push(code); else result.push(code); }
  return result;
}
let rope = ''; for (let i = 0; i < 130; i++) rope += 'abé😀\ud800';
function countText(text) { let n=0; for(let i=0;i<text.length;i++) n++; return n; }
let strings = ['', 'abc', 'é€😀\ud800x\udc00', rope, ('Ā' + 'abc'.repeat(20)).slice(1)];
let indices = [-Infinity, -2, -0, 0, 0.9, 1, 1.9, 2, 3, 4, 5, 1000, Infinity, NaN];
let lines = [];
for (let repeat = 0; repeat < 4; repeat++) {
  for(let s of strings) check(countText(s),s.length,"immutable length");
  for (let s of strings) for (let i of indices) {
    let r = scan(s, i), position = Number.isNaN(i) ? 0 : Math.trunc(i);
    let expectedCode = position >= 0 && position < s.length ? s.charCodeAt(position) : NaN;
    check(r[0], expectedCode * 3, 'code');
    check(r[1], s.charAt(position).repeat(3), 'char');
    check(r[2], s.codePointAt(position) * 3, 'point');
    let b = boxed(s, i); check(b[0], expectedCode, 'boxed');
  }
}
function changing(s) { let n=0; for(let i=0;i<4;i++) { n+=s.charCodeAt(0); s=i===1 ? 'B' : s; } return n; }
check(changing('A'), 262, 'receiver reassignment');
let oldCode=String.prototype.charCodeAt, oldChar=String.prototype.charAt, oldPoint=String.prototype.codePointAt;
let custom={charCodeAt() { return 7; }, charAt() { return 'z'; }, codePointAt() { return 9; }};
check(scan(custom, 0).join('/'), '21/zzz/27', 'non-string');
check(scan(new Proxy(custom,{get(t,k) { return t[k]; }}),0).join('/'),'21/zzz/27','proxy receiver');
let wrapper=new String('ab'); wrapper.charCodeAt=function() { return 8; };
check(scan(wrapper, 0)[0], 24, 'own method');
class S extends String { charCodeAt() { return 6; } }
check(scan(new S('ab'), 0)[0], 18, 'subclass');
for (let value of [undefined, null, NaN, -10, 4294967297, '12', {valueOf() { return 5; }}]) {
  String.prototype.charCodeAt=function() { return value; };
  check(boxed('abc', 1)[0], value, 'arbitrary replacement result');
}
String.prototype.charCodeAt=oldCode;
let order=[];
function index() { order.push('index'); String.prototype.charCodeAt=function() { return 99; }; return 1; }
check('AZ'.charCodeAt(index()), 90, 'callee captured before index');
String.prototype.charCodeAt=oldCode;
Object.defineProperty(String.prototype, 'charCodeAt', {configurable:true, get() { order.push('get'); return function(i) { order.push('call'); return 23; }; }});
function arg() { order.push('arg'); return 0; }
check('abc'.charCodeAt(arg()), 23, 'getter fallback');
Object.defineProperty(String.prototype, 'charCodeAt', {value:oldCode,writable:true,configurable:true});
check(order.join('/'), 'index/get/arg/call', 'evaluation order');
String.prototype.charCodeAt=17;
let methodThrew=false; try { boxed('abc',0); } catch(e) { methodThrew=e instanceof TypeError; }
String.prototype.charCodeAt=oldCode; check(methodThrew,true,'noncallable method');
delete String.prototype.charCodeAt; Object.prototype.charCodeAt=function() { return 42; };
check(boxed('abc',0)[0],42,'inherited replacement'); delete Object.prototype.charCodeAt;
Object.defineProperty(String.prototype,'charCodeAt',{value:oldCode,writable:true,configurable:true});
let conversions=0;
let objIndex={valueOf() { conversions++; return 1.9; }};
check(scan('abc',objIndex)[0], 294, 'index coercion'); check(conversions,9,'coercion once per call');
for (let method of ['charAt', 'codePointAt']) {
  let old=String.prototype[method], gets=0;
  Object.defineProperty(String.prototype, method, {configurable:true,get() { gets++; return function() { return method==='charAt' ? 'q' : 13; }; }});
  let r=scan('abc',0); check(gets,3,'replacement getter'); check(method==='charAt' ? r[1] : r[2], method==='charAt' ? 'qqq' : 39,'replacement call');
  Object.defineProperty(String.prototype, method, {value:old,writable:true,configurable:true});
}
let nullThrew=false; try { scan(null,0); } catch(e) { nullThrew=e instanceof TypeError; } check(nullThrew,true,'null receiver');
console.log('native strings ok');
