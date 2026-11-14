// Original Fetch Headers regression. Oracle: Node 24.16.0.
function check(name, value) { console.log(name, value); }
function throws(f) { try { f(); return 'none'; } catch(e) { return e.name; } }
const h = new Headers([['Z', ' z\t'], ['a', '1'], ['A', '2'], ['Set-Cookie', 'a=1'], ['set-cookie','b=2'], ['empty','']]);
check('sorted', JSON.stringify([...h]));
check('get', h.get('A')); check('cookie', h.get('SET-cookie'));
check('cookies', JSON.stringify(h.getSetCookie())); check('absent', h.get('missing') === null);
h.set('a',' 3\r\n'); h.append('a','4'); h.delete('Z');
check('changed', JSON.stringify([...h])); check('keys',JSON.stringify([...h.keys()])); check('values',JSON.stringify([...h.values()]));
check('has', h.has('a') && !h.has('z')); check('clone',JSON.stringify([...new Headers(h)]));
check('record',JSON.stringify([...new Headers({a: 2, b: null, c:undefined})]));
check('empty', new Headers().get('x') === null);
for(const n of ['', 'a b', ':x', 'é', '\0', '\u0100']) check('name '+JSON.stringify(n), throws(()=>h.get(n)));
for(const v of ['a\rb','a\nb','\0','\u0100',Symbol()]) check('value', throws(()=>h.set('ok',v)));
check('byte',new Headers({x:'\u0080\u00ff'}).get('x'));
check('trim',new Headers({x:'\r\n \tvalue\t \r\n'}).get('x'));
check('arity', [throws(()=>h.get()), throws(()=>h.set('x')), throws(()=>Headers()), throws(()=>Headers.prototype.get.call({})), throws(()=>h.forEach(1))].join(','));
check('bad init', [null,1,'abc',[[1]],[[1,2,3]],{[Symbol()]:1}].map(x=>throws(()=>new Headers(x))).join(','));
const mut = new Headers({b:'b',d:'d'}), seen=[];
mut.forEach((v,k,o)=>{ seen.push(k+v+(o===mut)); if(k==='b')mut.set('c','c'); }); check('live foreach',seen.join(','));
const it=mut.entries(); check('first', JSON.stringify(it.next())); mut.delete('b'); check('next',JSON.stringify(it.next()));
check('done',it.next().done); mut.set('e','e'); if(typeof JAWSM!=='undefined'&&!it.next().done)throw Error('completed iterator');
class Sub extends Headers {} check('subclass',new Sub({x:1}) instanceof Sub);
check('tag',Object.prototype.toString.call(h)); check('alias',h.entries===h[Symbol.iterator]);
check('lengths',[Headers.length,h.append.length,h.delete.length,h.get.length,h.getSetCookie.length,h.has.length,h.set.length,h.forEach.length,h.entries.length].join(','));
if(typeof JAWSM!=='undefined') {
  for(const key of Object.getOwnPropertyNames(Headers.prototype)) {
    const d=Object.getOwnPropertyDescriptor(Headers.prototype,key);
    if(typeof d.value==='function'&&!/\[native code\]/.test(Function.prototype.toString.call(d.value)))throw Error('native '+key);
  }
  if(!/\[native code\]/.test(Function.prototype.toString.call(Headers)))throw Error('native constructor');
}
check('native',true);
// Internals must not call user-overridden iteration, push, or string helpers.
if (typeof JAWSM !== 'undefined') {
  const savePush=Array.prototype.push, saveLower=String.prototype.toLowerCase;
  Array.prototype.push=function(){throw Error('push')};String.prototype.toLowerCase=function(){throw Error('lower')};
  const value=new Headers({UPPER:'ok'}).get('upper');Array.prototype.push=savePush;String.prototype.toLowerCase=saveLower;
  check('intrinsics',value);
} else check('intrinsics','ok');

const prefix=new Headers([['set','1'],['set','2'],['s','3']]);check('prefix names',JSON.stringify([...prefix])+':'+JSON.stringify(prefix.getSetCookie()));
