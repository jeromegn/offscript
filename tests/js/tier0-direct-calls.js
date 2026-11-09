// Interpreted calls entered directly from tier 0's call handler
// (docs/tier0-direct-calls.md): receivers, exceptions through frames,
// arguments objects, and strict self tail calls once the direct path is live.
(function () {
function add(a,b){return a+b;}
function fact(n){return n<=1?1:n*fact(n-1);}
function thrower(x){ if(x>2) throw new Error("boom"+x); return x; }
function wrap(x){ try { return thrower(x); } catch(e){ return e.message; } }
function nested(x){ return thrower(x)+1; }
function sloppyThis(){ return typeof this; }
function strictThis(){ "use strict"; return this===undefined; }
function args(){ return arguments.length+":"+arguments[1]; }
function rest(a,...r){ return r.length; }
function closure(n){ var k=n; return function(){ return ++k; }; }
function tail(n,acc){ "use strict"; if(n===0) return acc; return tail(n-1,acc+n); }
function deep(n){ return n===0?0:1+deep(n-1); }
var o={v:7,m:function(){return this.v;}};
var c=closure(5);
var out=[add(1,2),fact(10),wrap(1),wrap(5),sloppyThis(),strictThis(),args(1,2,3),rest(1,2,3),c(),c(),o.m(),tail(100000,0)];
try{ nested(9);}catch(e){out.push("caught "+e.message);}
try{ deep(100000);}catch(e){out.push(e instanceof RangeError?"RangeError":"other "+e);}
out.push(deep(500));
var arrow=(function(){ return (()=>this.q); }).call({q:42}); out.push(arrow());
function defaults(a,b=a+1){return a+b;} out.push(defaults(1));
function gen(){ return [1,2,3].map(function(x){return add(x,1);}).join(","); } out.push(gen());
print(out.join(" | "));

})();
(function () {
var out=[];
function P(x){this.x=x;}
P.prototype.get=function(){return this.x;};
P.prototype.inc=function(n){this.x+=n;return this;};
P.prototype.chain=function(){return this.inc(1).inc(2).get();};
out.push(new P(1).chain());
function fin(n){ try { if(n) throw 1; return "a"; } finally { out.push("f"+n); } }
function useFin(n){ try { return fin(n); } catch(e){ return "c"+e; } finally { out.push("g"); } }
out.push(useFin(0), useFin(1));
function sw(t){ switch(t){case 1: return one(); case 2: return two(); default: return "d";} }
function one(){return "1";} function two(){return "2";}
out.push(sw(1)+sw(2)+sw(3));
function vararg(){ var s=0; for(var i=0;i<arguments.length;i++) s+=arguments[i]; return s; }
out.push(vararg(), vararg(1,2,3,4,5,6));
function many(a,b,c,d,e,f){ return [a,b,c,d,e,f].join(""); }
out.push(many(1,2), many(1,2,3,4,5,6,7));
function outer(){ var v=10; function inner(k){ return v+k; } return inner(1)+inner(2); }
out.push(outer());
function rec(o,d){ if(!o) return d; return rec(o.next,d+1); }
out.push(rec({next:{next:{next:null}}},0));
var obj={ a:1, f:function(){ var self=this; return (function(){ return self.a + (this===undefined?0:1); })(); } };
out.push(obj.f());
function lit(){ return {k:1}; } out.push(lit().k);
function undef(){ } out.push(String(undef()));
function strictSelf(n){ "use strict"; return n>0 ? strictSelf(n-1) : this; } out.push(String(strictSelf(3)));
function callWith(f,x){ return f(x); } out.push(callWith(function(q){return q*2;},21));
function getter(){ return { get v(){ return inner2(); } }; } function inner2(){ return 5; } out.push(getter().v);
function ctor(){ this.t = helper(); } function helper(){ return 9; } out.push(new ctor().t);
function loopCall(){ var s=""; for(var k in {a:1,b:2}) s+=id(k); return s; } function id(x){return x;} out.push(loopCall());
function thrower(){ null.x; } function safe(){ try{ thrower(); }catch(e){ return e instanceof TypeError; } } out.push(safe());
function nestedTry(){ try { try { thrower(); } finally { out.push("in"); } } catch(e){ return "out"; } } out.push(nestedTry());
function a3(x){ return b3(x)+1; } function b3(x){ return c3(x)+1; } function c3(x){ if(x) throw new Error("deep"); return 0; }
try{ a3(1);}catch(e){ out.push(e.message); } out.push(a3(0));
function str(){ return "abc".replace(/b/,function(m){return up(m);}); } function up(s){return s.toUpperCase();} out.push(str());
function apply1(){ return add2.apply(null,[1,2]) + add2.call(null,3,4); } function add2(a,b){return a+b;} out.push(apply1());
function lab(){ a: for(var i=0;i<3;i++){ for(var j=0;j<3;j++){ if(id(j)==1) continue a; if(id(i)==2) break a; } } return i+""+j; } out.push(lab());
print(out.join(" | "));

})();
(function () {
"use strict";
var out=[];
function P(toks){ this.t=toks; this.i=0; }
P.prototype.peek=function(){ return this.t[this.i]; };
P.prototype.next=function(){ return this.t[this.i++]; };
P.prototype.atom=function(){ return {type:"id",name:this.next()}; };
P.prototype.op=function(left,minPrec,forInit){
  var prec = this.peek()==="+" ? 1 : null;
  if (prec != null && prec > minPrec) {
    this.next();
    var right = this.op(this.atom(), prec, forInit);
    var node = {type:"bin",left:left,right:right};
    return this.op(node, minPrec, forInit);
  }
  return left;
};
P.prototype.ops=function(forInit){ var e=this.atom(); return this.op(e,-1,forInit); };
P.prototype.assign=function(forInit,errs){
  var own=false; if(!errs){ errs={}; own=true; }
  var left=this.ops(forInit);
  if(this.peek()==="="){ var node={type:"assign"}; node.left=left; this.next(); node.right=this.assign(forInit); return node; }
  return left;
};
function show(n){ return n.type==="id"?n.name:n.type==="bin"?"("+show(n.left)+"+"+show(n.right)+")":show(n.left)+"="+show(n.right); }
out.push(show(new P(["a","+","b"]).assign()));
out.push(show(new P(["x","=","a"]).assign()));
out.push(show(new P(["x","=","a","+","b"]).assign()));
out.push(show(new P(["x","=","a","+","b","+","c"]).assign(false)));
print(out.join(" | "));

})();
(function () {
"use strict";
var log = [];
function tail(n, acc) { log.push(n); if (n === 0) return acc; return tail(n - 1, acc + n); }
function wrap() { var r = tail(2, 0); return r; }
function wrap2() { return tail(1, 5); }
print([wrap(), wrap(), wrap2(), wrap2(), tail(50000, 0)].join(",") + " " + log.slice(0, 10).join(""));
})();
