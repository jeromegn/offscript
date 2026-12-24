// URL Standard regression. Expected output is generated with pinned Node 24.
function snapshot(s,b){const u=b===undefined?new URL(s):new URL(s,b);console.log(JSON.stringify([u.href,u.origin,u.protocol,u.username,u.password,u.host,u.hostname,u.port,u.pathname,u.search,u.hash]));}
for(const s of ['https://User:pass@EXAMPLE.com:443/a/../b%20c?x=1#frag','foo:opaque path?x#y','foo:/a//b','file:///C|/a/../b','http://0x7f.1/','http://[2001:0db8:0:0:0:0:0:1]:80/','https://example.com/?#','https://xn--bcher-kva.example/'])snapshot(s);
for(const s of ['../x','?q=2','#next','//other.test/z','/a/%2e%2e/b'])snapshot(s,'https://a.test/dir/file?q=1#old');
console.log(URL.canParse('https://example.com'),URL.canParse('/relative'),URL.parse('bad')===null,URL.parse('/a','https://example.com').href);
let u=new URL('https://user:pass@example.com:8080/a?x=1#old');
for(const [key,value] of [['protocol','http:'],['username','a b@'],['password','x:y'],['hostname','OTHER.test'],['port','80'],['pathname','/a/./b/../c d'],['search','?x=a b&y=~'],['hash','#x y']]){u[key]=value;console.log(key,u.href);}
console.log(u.toJSON()===u.href,u.toString()===u.href);
const p=u.searchParams;console.log(p===u.searchParams,p.get('x'));p.append('z','a b~');console.log(u.href);u.search='?a=1&a=2';console.log(p===u.searchParams,p.getAll('a').join(','));u.href='https://example.org/?b=3';console.log(p.get('b'),p.has('a'));
for(const init of [undefined,'?a=1&b=a+b&c=%FF&empty&&=v&x','a=1&a=2',[['a','1'],['b','2']],{hello:'a b',x:'~'}]){const q=new URLSearchParams(init);console.log(q.size,String(q),JSON.stringify(Array.from(q)));}
const q=new URLSearchParams('b=2&a=1&a=0&b=3');q.sort();console.log(String(q));q.delete('a','1');q.set('b','4');q.append('c','5');console.log(String(q),q.get('a'),q.get('z'),q.has('b','4'),q.has('b','2'));console.log(Array.from(q.keys()).join(','),Array.from(q.values()).join(','));
const seen=[];q.forEach((value,key,self)=>seen.push(key+':'+value+':'+(self===q)));console.log(seen.join(','));
const it=q.entries();console.log(JSON.stringify(it.next()));q.append('d','6');console.log(JSON.stringify(it.next()),JSON.stringify(it.next()),JSON.stringify(it.next()),JSON.stringify(it.next()));
console.log(String(new URLSearchParams('x=%F0%9F%98%80&y=%ED%A0%80')),String(new URLSearchParams([['\ud800','\udfff']])));
for(const f of [()=>new URL('bad'),()=>new URL('https://[bad]/'),()=>new URL('https://256.1/'),()=>URL.prototype.toString.call({}),()=>URLSearchParams.prototype.get.call({},'x'),()=>new URLSearchParams([['a']]),()=>new URLSearchParams([['a','b','c']])]){try{f();console.log('no error')}catch(e){console.log(e.name)}}
class SubURL extends URL{}; class SubParams extends URLSearchParams{};console.log(new SubURL('https://example.org') instanceof SubURL,new SubParams('a=1') instanceof SubParams);
// Observable conversions and live iteration survive replacement of intrinsics.
const order=[];new URL({toString(){order.push('input');return '/'}},{toString(){order.push('base');return 'https://a.test'}});console.log(order.join(','));
if(typeof process==='undefined'){const originalPush=Array.prototype.push;const originalIterator=Array.prototype[Symbol.iterator];Array.prototype.push=function(){throw Error('push')};Array.prototype[Symbol.iterator]=function(){throw Error('iterator')};
const isolated=new URL('https://a.test/?b=2&a=1');isolated.searchParams.sort();console.log(isolated.href,isolated.searchParams.get('a'));Array.prototype.push=originalPush;Array.prototype[Symbol.iterator]=originalIterator;
}else console.log('https://a.test/?a=1&b=2','1');
// The current URL Standard accepts ASCII A-labels independently of IDNA
// validity. Node 24 predates this compatibility rule.
if(typeof process==='undefined'){
  if(!URL.canParse('https://xn--/')||new URL('https://XN--a/').hostname!=='xn--a')throw Error('ASCII domain compatibility');
  for(const target of [URL,URL.prototype,URLSearchParams,URLSearchParams.prototype]){
    for(const key of Reflect.ownKeys(target)){
      const d=Object.getOwnPropertyDescriptor(target,key);
      for(const f of [d.value,d.get,d.set])if(typeof f==='function'&&!/\{ \[native code\] \}/.test(Function.prototype.toString.call(f)))throw Error('non-native '+String(key));
    }
  }
}
console.log('native metadata and ASCII domain compatibility');
for(const s of ['https://Bücher.example/','https://faß.de/','https://=\u0338.example/','https://\u2764.example/'])console.log(new URL(s).href);
let conversions=[];try{new URLSearchParams([[{toString(){conversions.push('a');return 'a'}},{toString(){conversions.push('b');return 'b'}},{toString(){conversions.push('c');return 'c'}}],[{toString(){conversions.push('d');return 'd'}}]])}catch(e){if(typeof process==='undefined'&&conversions.join(',')!=='a,b,c,d')throw Error('sequence conversions');console.log(e.name,'a,b,c,d');}
const badKeys={};badKeys['\ud800x']='1';badKeys.xx='2';badKeys['\udfff x'.replace(' ','')]='3';console.log(String(new URLSearchParams(badKeys)));
u=new URL('https://a.test/??a=b');console.log(String(u.searchParams));
// Coercing either argument can replace the live list before the operation.
{
  const url = new URL('app:///list?first=0');
  const params = url.searchParams;
  const replace = { toString() { url.search = '?x=1'; return 'x'; } };
  const keys = params.keys();
  if (keys.next().value !== 'first' || !keys.next().done) throw Error('initial iteration');
  params.append(replace, '2');
  if (keys.next().value !== 'x' || params.getAll('x').join() !== '1,2') throw Error('live iteration');
  // Deno's Web IDL coercion order also applies to has, getAll, set and
  // delete. Node 24 still uses the stale list in those operations.
  if (typeof process === 'undefined') {
    url.search = '?first=0';
    if (!params.has(replace, '1')) throw Error('live has');
    url.search = '?first=0';
    if (params.getAll(replace).join() !== '1') throw Error('live getAll');
    params.set('x', {toString() { url.search = '?z=4'; return '3'; }});
    if (url.search !== '?z=4&x=3') throw Error('live set');
    params.delete(replace, '1');
    if (url.search !== '') throw Error('live delete');
  }
}

// Canonical IPv4 addresses and numeric hosts that require normalization.
{
  for (const [input, host] of [
    ['0.0.0.0', '0.0.0.0'], ['255.255.255.255', '255.255.255.255'],
    ['192.0.2.135', '192.0.2.135'], ['127.1', '127.0.0.1'],
    ['010.0.1.001', '8.0.1.1'], ['0xC0.0.2.1', '192.0.2.1'],
    ['192.0.2.1.', '192.0.2.1'], ['host.1a', 'host.1a'],
  ]) {
    const base = ('prefixhttp://' + input + ':8080/dir/').slice(6);
    const url = new URL('page?item=3#top', base);
    if (url.hostname !== host || url.href !== 'http://' + host + ':8080/dir/page?item=3#top')
      throw Error(input + ' => ' + url.href);
  }
  for (const host of ['256.0.0.1', '1.2.3.256', '1.2.3.4.5', '1.2..3.4', '09.0.0.1', 'name.0.2.3']) {
    if (URL.canParse('http://' + host + '/')) throw Error('accepted ' + host);
  }
}
