function eq(a,b) { if(a!==b) throw Error(a+' !== '+b); }
function loops(n) {
 var obj={a:1,b:2,c:3}, seen='', key, heads=[];
 for(var k in obj) { if(k==='a') delete obj.b; seen+=k; }
 eq(seen,'ac');
 for(let k in {x:1,y:2}) heads.push(()=>k);
 eq(heads[0](),'x'); eq(heads[1](),'y');
 for(const [a,b] in {xy:1,zw:2}) heads.push(()=>a+b);
 eq(heads[2](),'xy'); eq(heads[3](),'zw');
 var target={}, i=0;
 for(target[i++] in {u:1,v:2}) {}
 eq(i,2); eq(target[0],'u'); eq(target[1],'v');
 var x={outer:1};
 try { for(let x in x) {} throw 'missing TDZ'; }
 catch(e) { eq(e instanceof ReferenceError,true); }
 eq(x.outer,1);
 var captured;
 try { for(let x in {throwing:1}) { captured=()=>x; throw 42; } }
 catch(e) { eq(e,42); }
 eq(captured(),'throwing'); eq(x.outer,1);
 var visits=0;
 outer: for(let a in {a:1,b:2}) {
   for(let b in {x:1,y:2}) { visits++; continue outer; }
 }
 eq(visits,2);
 for(key in null) throw 'null enumerated';
 for(key in undefined) throw 'undefined enumerated';
 var stringKeys=''; for(key in 'abc') stringKeys+=key;
 eq(stringKeys,'012');
 var inherited=Object.create({parent:1}); inherited.own=1;
 seen=''; for(key in inherited) seen+=key+',';
 eq(seen,'own,parent,');
 return n;
}
for(var pass=0;pass<5;pass++) eq(loops(pass),pass);
function proxies() {
 var object={a:1,b:2}, seen='';
 var p=new Proxy(object,{});
 for(var key in p) { seen+=key; if(key==='a') delete object.b; }
 eq(seen,'a');
}
for(var pass=0;pass<4;pass++) proxies();
function* suspended() {
 for(let key in {a:1,b:2}) { yield ()=>key; }
}
for(var pass=0;pass<4;pass++) {
 var it=suspended(), a=it.next().value, b=it.next().value;
 eq(a(),'a'); eq(b(),'b'); eq(it.next().done,true);
}
// Also exercise top-level interpretation of the same enumeration order.
var topKeys=''; for(var topKey in {a:1,b:2}) topKeys+=topKey;
eq(topKeys,'ab');
print('oxc for-in ok');
