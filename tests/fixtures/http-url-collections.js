function exerciseURLCollections() {
  var out = [], pieces = ['', 'a', '.', '..', '%2e', '.%2E', '%2e.', '%2E%2e', 'a%2eb', 'é😀', 'a b', '%2F', '%', '%2', '...'];
  for (var i = 0; i < pieces.length; i++) {
    for (var j = 0; j < pieces.length; j++) {
      var path = '/base/' + pieces[i] + '/' + pieces[j];
      var u = new URL('http://example.test/'); u.pathname = path;
      var relative = new URL(pieces[i] + '\\' + pieces[j], 'http://example.test/one/two/');
      out.push([u.pathname, relative.href]);
    }
  }
  var paths = ['', '/', '//', '///', '\\', '/..', '..', '../..', 'a/../..', '/././', '/a//../', '/%2e%2e//', '/?x#y', '/a%2Fb/..', '/\ud800/../😀'];
  for (var k = 0; k < paths.length; k++) { var u = new URL('http://example.test'); u.pathname = paths[k]; out.push(u.href); }
  var queries = ['', '&', '&&&', '=', '==', '&a&&b=&', '=a&b=c=d', 'a=1&a=2', 'a+b=%2B+%20', '%E0%80%80=%FF', 'a=%&b=%0&c=%GG', '😀=é&x=\ud800', '%00=%EF%BB%BF'];
  for (var q = 0; q < queries.length; q++) {
    var p = new URLSearchParams(queries[q]), pairs = [];
    p.forEach(function(v, k) { pairs.push([k,v]); });
    out.push([pairs,p.toString(),p.size]);
    p.append('é 😀','x=y&z'); p.sort(); out.push(p.toString());
    var u = new URL('http://example.test/?' + queries[q]);
    u.searchParams.append('q','+ &'); out.push([u.href,u.searchParams.toString()]);
  }
  return out;
}
