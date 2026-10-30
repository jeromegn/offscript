function once() {
    var s = '', i, n = 0;
    for (i = 0; i < 3000; i++) s += 'ab' + (i % 10);
    for (i = 0; i < s.length; i++) n += s.charCodeAt(i) + (s.charAt(i) === 'a' ? 1 : 0);
    var parts = [];
    for (i = 0; i < 500; i++) parts.push(s.slice(i * 3, i * 3 + 7));
    var joined = parts.join(',');
    n += joined.length + joined.indexOf('9ab') + (joined < s ? 1 : 0);
    var t = 0;
    for (i = 0; i < 500; i++) t += parts[i].toUpperCase().length + parts[i].split('a').length;
    return n + t;
}
var __bench = {
  run: function () { var t = 0; for (var k = 0; k < 3; k++) t += once(); return t; },
  check: function (v) { return String(v); }
};
