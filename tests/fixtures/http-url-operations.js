function exerciseURL() {
  var out = [], p = new URLSearchParams('?a=1&a=2&space=hello+world&bad=%FF%ZZ&bom=%EF%BB%BF&emoji=%F0%9F%98%80');
  out.push([p.size,p.get('a'),p.getAll('a'),p.get('missing'),p.get('space'),p.get('bad'),p.get('bom'),p.get('emoji'),p.toString()]);
  p.set('a','3'); p.append('a','4'); p.delete('a','3'); out.push([p.getAll('a'),p.has('a','4'),p.has('a',undefined)]);
  p = new URLSearchParams([['b','1'],['a','first'],['a','second'],['😀','x'],['\uFFFD','y']]); p.sort(); out.push(p.toString());
  var seen=[]; p=new URLSearchParams('a=1&b=2'); p.forEach(function(v,k){seen.push(k+v);if(k==='a'){p.append('c','3');p.delete('b');}});out.push(seen);
  var it=p.entries();out.push(it.next());p.append('d','4');out.push(it.next());out.push(it.next());out.push(it.next());p.append('e','5');out.push(it.next());
  p=new URLSearchParams({a:'\uD800',b:'\uDC00',c:'!~()* -._',d:'\uFEFF'});out.push(p.toString());
  var u=new URL('../item?q=one+two&q=three#frag','https://user:pw@EXAMPLE.com:443/a/b/');
  var params=u.searchParams;params.set('q','a b~');out.push([u.href,u.origin,u.pathname,u.search,params===u.searchParams]);
  u.search='?z=1&z=2';out.push([params.getAll('z'),params===u.searchParams]);
  u.href='http://example.org:80/';out.push([params.size,params===u.searchParams]);
  params.append('x','雪');u.pathname='/a/../b?c#d';u.hash='a b';u.username='a:b';u.password='p@ss';out.push(u.href);
  u.port='8080junk';u.hostname='LOCALHOST';u.protocol='https';out.push(u.href);u.port='99999';out.push(u.port);
  u.search='?';u.hash='#';out.push([u.href,u.search,u.hash]);params.sort();out.push(u.href);
  out.push([new URL('http://127.1').hostname,new URL('https://[0:0:0:0:0:ffff:192.0.2.1]:443/').hostname]);
  out.push([URL.canParse('/path','http://example.com'),URL.canParse('http://a:99999'),URL.parse('http://a:99999')]);
  var failures=0;
  try {new URLSearchParams([['a']]);}catch(e){failures++;}
  try {new URL();}catch(e){failures++;}
  try {new URLSearchParams().append('a');}catch(e){failures++;}
  try {URLSearchParams.prototype.get.call({});}catch(e){failures++;}
  out.push(failures);
  out.push([new URLSearchParams(null).toString(),new URLSearchParams(0).toString()]);
  var coercible={toString:function(){return 'http://example.com/';},valueOf:function(){return 'http://wrong/';}};
  out.push(new URL(coercible).href);
  var reads=0,iterable={};Object.defineProperty(iterable,Symbol.iterator,{get:function(){reads++;return function(){var done=false;return {next:function(){if(done)return {done:true};done=true;return {value:['a','b'],done:false};}};};}});
  out.push([new URLSearchParams(iterable).toString(),reads]);
  return out;
}
