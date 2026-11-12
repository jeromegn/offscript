function mono(o) { return o.x; }
function poly(o) { return o.x; }
function invoke(f) {return f(1);}
function f(x){return x+1;}function g(x){return x-1;}
function calc(a,b){return a+b;}
function big(a,b){return a+b;}
function idx(a,i){return a[i];}
var own={x:1};var proto={x:2};var child=Object.create(proto);child.y=1;
var another={z:1,x:3};var total=0;
for(var i=0;i<10;i++){total+=mono(own)+poly(i&1?own:another)+invoke(i&1?f:g)+calc(i,1)+big(1073741823,1)+idx([4],0)+mono(child);}
print(total);
