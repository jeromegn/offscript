function exerciseURLHost() {
  var out = [];
  function parse(input) {
    try { var u = new URL(input); return [u.href, u.hostname, u.port, u.username, u.password]; }
    catch (e) { return ['error']; }
  }
  var hosts = [
    'example.test', 'EXAMPLE.test.', '.', '..', 'example..test', 'example.1a',
    '0', '0x', '0XfF', '00', '0177.1', '0x7f.1', '127.1', '127.0.1',
    '127.0.0.1.', '255.255.255.255', '4294967295', '4294967296',
    '256.1', '1.256.1', '1.2.256.1', '1.16777215', '1.16777216',
    '1.2.65535', '1.2.65536', '1.2.3.255', '1.2.3.256',
    '1.2.3.4.5', '1..2', '.1', '1..', '1.2.3.4..', '08', '09',
    '1.08', '1.0x', '0xg', 'example.0x', 'example.09',
    '9999999999999999999999999999999999',
    '9999999999999999999999999999999999a',
    '0xffffffffffffffffffffffffffffffff',
    '0xfffffffffffffffffffffffffffffffg',
    '0000000000000000000000000000000177.1',
    'ex%61mple.test', '%31%32%37.1', 'bad%00host', 'bad%20host',
    'bad%2fhost', 'bad%25host', 'bad%5chost', 'bad%7fhost', 'bad^host',
    '[::1]', '[::ffff:127.0.0.1]'
  ];
  for (var i = 0; i < hosts.length; i++) out.push([hosts[i], parse('http://' + hosts[i] + '/path?q#f')]);
  var ports = ['', '0', '80', '443', '65535', '65536', '9999999999999999999',
    '00000000000000000000000000000000000080', '00065535', '00065536',
    '-1', '+80', '1.5', '0x50', '8a', '%38%30'];
  for (var p = 0; p < ports.length; p++) {
    out.push(['http:' + ports[p], parse('http://example.test:' + ports[p] + '/')]);
    out.push(['https:' + ports[p], parse('https://example.test:' + ports[p] + '/')]);
    var u = new URL('http://example.test:123/path');
    u.port = ports[p]; out.push(['set-port:' + ports[p], u.href]);
  }
  var authorities = ['a@b@127.1:80', 'a:b:c@EXAMPLE.test:81', '@example.test',
    'a%40b@127.1', 'a@b@c@example.test', 'example.test:80', '[::1]:80'];
  var ends = ['', '/', '?q', '#f', '\\path?q#f'];
  for (var a = 0; a < authorities.length; a++) {
    for (var e = 0; e < ends.length; e++) {
      var input = 'http://' + authorities[a] + ends[e];
      out.push([input, parse(input)]);
    }
  }
  for (var h = 0; h < hosts.length; h++) {
    var url = new URL('http://original.test:123/path');
    url.hostname = hosts[h]; out.push(['set-host:' + hosts[h], url.href]);
  }
  return out;
}
