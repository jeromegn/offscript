function exerciseURLAllocationPaths() {
  var out = [], all = '';
  for (var i = 0; i < 128; i++) all += String.fromCharCode(i);
  var texts = ['', 'ascii-safe_123', all, 'é😀\ud800x\udfff', '\ufeff', 'a +%&=#/?:', '%00%EF%BB%BF', '%E0%A0%80%F0%90%80%80', '%E0%80%80%ED%A0%80%F4%90%80%80', '%a%GG%2+'];
  for (var n = 0; n < texts.length; n++) {
    var p = new URLSearchParams(); p.set('q',texts[n]);
    var encoded = p.toString(); out.push([encoded,new URLSearchParams(encoded).get('q'),p.toString()]);
    var decoded = new URLSearchParams('x='+texts[n]); out.push([decoded.getAll('x'),decoded.toString()]);
    // Deno 2.8.0 omits the current standard's path encoding of '^'. That case
    // is asserted separately against the standard, not this native oracle.
    var path = n === 2 ? all.slice(0,94) + all.slice(95) : texts[n];
    var u = new URL('http://example.test/'); u.pathname=path;u.search=texts[n];u.hash=texts[n];u.username=texts[n];u.password=texts[n];
    out.push([u.href,u.pathname,u.search,u.hash]);
  }
  var u = new URL('http://example.test/?b=two%20words&a=1&a=2'), p = u.searchParams;
  var it = p.entries(), saved = it.next().value;
  p.set('a','3'); p.append('c','four words'); out.push([u.href,u.search,p.toString(),saved,it.next().value]);
  p.delete('b');p.sort();out.push([u.href,p===u.searchParams,p.toString()]);
  u.search='?z=%2B+%EF%BB%BF';out.push([p===u.searchParams,p.get('z'),u.href,p.toString()]);
  p.delete('missing');out.push([u.href,u.search]);
  u.href='http://example.test/other?first=1';out.push([p===u.searchParams,p.toString()]);
  p.append({toString:function(){u.search='?reset=1';return 'added';}},'2');out.push([p.toString(),u.href]);
  p.set('added',{toString:function(){u.search='?another=3';return '4';}});out.push([p.toString(),u.href]);
  out.push(p.get({toString:function(){u.search='?read=5';return 'read';}}));
  var empty = new URL('http://example.test/?');empty.searchParams.sort();out.push(empty.href);
  return out;
}
