var out, o, a, b, p, s, big, small;
// Small integers as immediate Numbers (docs/small-integers-immediate.md):
// arithmetic and comparisons at the range edges, -0, Map and Set keys from
// many integer sources, and a popped zero (the identity sentinel).
function t(label, f){ try { print(label + ": " + f()); } catch (e) { print(label + " THREW " + e); } }
function makeRng(seed) { var s = seed >>> 0; return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; }; }
out=[];
out.push(1+2, 5-7, 3*4, 7/2, 10%3, -0 === 0, 1/(-0), 536870911+1, -536870912-1, 2**31, 0.5+0.5, typeof 5, typeof 1.5);
out.push(5===5, 5==="5", 5==5.0, [1,2,3].indexOf(2), (3).toString(), String(-7), 12|0, 7>>>1, -1>>>0, ~5, 1<<30, 1<<31);
out.push(JSON.stringify({a:1,b:[2,3.5,-4]}), [3,1,2].sort().join(), new Map([[1,"a"],[2,"b"]]).get(2), new Set([1,1,2]).size, isNaN(5), Number.isInteger(5), Math.max(1,2), parseInt("42"), +"17");
var o={}; o[3]="x"; out.push(o[3], Object.keys(o).join(), "abc"[1], "abc".charCodeAt(1), [10,20][1], 5 ? "t":"f", 0 ? "t":"f", !0, !1, !5);
function f(a,b){return a+b;} out.push(f(1,2), f(1.5,2), f(1,"2"));
s=0; for (var i=0;i<100000;i++){ s+=i; } out.push(s);
out.push(Object.is(0,-0), Object.is(5,5), 0 === -0, [0].includes(-0), new Map([[0,"z"]]).get(-0));
print(out.join(" | "));
out=[];
big=536870911, small=-536870912;
out.push(big+1, big+big, small-1, small+small, small-big, big-small, 0-0, 1-1, -1+1, 5-(-0), (-0)+(-0), 1/((-0)-0), 1/(0-0), 1/((-0)+0));
out.push(3<5, 5<3, 3<=3, 3>=4, -1<0, 0<-0, -0<0, 0<=-0, 2>1.5, 1.5>2, 3<"5", "3"<5, NaN<1, 1<NaN, 5===5, 5===5.0, 0===-0, -0===0, NaN===NaN, 5==="5", 5===null, 1===true, 0===false, 0===undefined);
out.push(big===big, big===536870911, 536870912===536870912, 536870912===536870911+1, small===-536870912, 1e9===1e9, 1e9-1e9, 2147483647+1, -2147483648-1);
a=[]; for (var i=-3;i<4;i++) a.push(i-1, i+1, i<0, i===0);
out.push(a.join(","));
print(out.join(" | "));
t("map int keys", function(){ var m=new Map(); for (var i=0;i<1000;i++) m.set(i,i*2); return m.get(500)+","+m.size+","+m.has(999)+","+m.has(1000); });
t("map neg keys", function(){ var m=new Map(); m.set(-1,"a"); m.set(0,"z"); m.set(-0,"nz"); m.set(1.5,"f"); m.set(1e12,"b"); return [m.get(-1),m.get(0),m.get(1.5),m.get(1e12),m.size].join(); });
t("set", function(){ var s=new Set(); for (var i=0;i<300;i++) s.add(i%7); s.delete(3); return [...s].join(""); });
t("map iterate", function(){ var m=new Map([[1,2],[3,4]]); var o=[]; m.forEach(function(v,k){o.push(k+v);}); for (var [k,v] of m) o.push(k*v); return o.join(); });
t("weakmap", function(){ var w=new WeakMap(), k={}; w.set(k,5); return w.get(k); });
t("map obj values", function(){ var m=new Map(); m.set("a",{n:1}); m.set(2,{n:2}); return m.get("a").n+m.get(2).n; });
t("map big", function(){ var m=new Map(); for (var i=0;i<100000;i++) m.set(i,{v:i}); var s=0; for (var i=0;i<100000;i+=1000) s+=m.get(i).v; return s; });
t("set of mixed", function(){ var s=new Set([1,"1",1.0,true,null,undefined,NaN,NaN]); return s.size; });
t("map delete", function(){ var m=new Map(); for (var i=0;i<50;i++) m.set(i,i); for (var i=0;i<50;i+=2) m.delete(i); return m.size+","+m.get(1)+","+m.get(2); });
t("floor key", function(){ var m=new Map(); for (var i=0;i<700;i++) m.set(i,[]); var rng=makeRng(555), bad=0; for (var i=0;i<2800;i++){ var a=Math.floor(rng()*700); if (m.get(a)===undefined) bad++; } return bad; });
t("div key", function(){ var m=new Map(); m.set(3,"x"); return [m.get(6/2), m.get(9/3), m.get(Math.sqrt(9)), m.get(parseInt("3")), m.get(Number("3")), m.get(3.0), m.get("3".length+2), m.get([1,2,3].length), m.get(~~3.7), m.get(Math.round(2.6)), m.get(+"3"), m.get(JSON.parse("3")), m.get(Math.max(1,3)), m.get(new Number(3).valueOf())].join(); });
t("set has", function(){ var s=new Set([0,1,2]); return [s.has(4/2), s.has(Math.floor(1.9)), s.has(-0), s.has(Math.abs(-2)), s.has(2**1), s.has(Math.min(2,5))].join(); });
t("pow", function(){ var r=makeRng(1); var o=[]; for (var i=0;i<5;i++) o.push(Math.floor(Math.pow(r(),3)*3000)); var m=new Map(); for (var i=0;i<3000;i++) m.set(i,1); return o.map(function(x){return m.has(x);}).join(); });
t("typed", function(){ var u=new Uint8Array([3]); var f=new Float64Array([3]); var m=new Map([[3,"x"]]); return [m.get(u[0]), m.get(f[0]), m.get(new Int32Array([3])[0])].join(); });
t("string idx", function(){ var m=new Map([[3,"x"]]); return [m.get("abcd".indexOf("d")), m.get("abc".charCodeAt(0)-94), m.get([5,3].sort()[0]), m.get(Date.UTC(1970,0,1,0,0,0,3))].join(); });
o=[];
o.push([5,0].length, [0,5].length, [1,0,2].join(), [0].length, [0][0], JSON.stringify([5,0]), JSON.stringify([0,0]));
b=[5,0]; o.push(b[1], b.length, 1 in b, b.hasOwnProperty(1), Object.keys(b).join());
p=b.pop(); o.push(p, b.length);
var c=[5,7]; o.push(c.pop(), c.length);
var d=[5,1]; o.push(d.pop(), d.length);
var e=[5,-1]; o.push(e.pop(), e.length);
var z=0; var f=[5,z]; o.push(f.pop(), f.length);
var g=[5,0.0]; g[1]=0; o.push(g.pop(), g.length);
var h=[5]; h[1]=0; o.push(h.pop(), h.length);
var k=[5,0,9]; k.length=2; o.push(k.pop(), k.length);
print(o.join(" | "));
