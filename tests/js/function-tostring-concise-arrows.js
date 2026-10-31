// A concise arrow body that ends in a regular expression literal or a
// template with substitutions reports its whole text: the parser's span of
// the last token covered the token before such a literal's last part.
function check(actual, expected) {
  if (actual !== expected) throw new Error('expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
}
var regexp = a => /abc/g;
check(regexp.toString(), 'a => /abc/g');
var template = a => `x${a}y${a}z`;
check(template.toString(), 'a => `x${a}y${a}z`');
var single = (a) => `${a}`;
check(single.toString(), '(a) => `${a}`');
var nested = a => `p${`q${a}`}r`;
check(nested.toString(), 'a => `p${`q${a}`}r`');
var plain = a => `plain`;
check(plain.toString(), 'a => `plain`');
var division = (a, b) => a / b / 2;
check(division.toString(), '(a, b) => a / b / 2');
var inObject = { f: a => /x/.test(a) };
check(inObject.f.toString(), 'a => /x/.test(a)');
check(String(function () { return a => `${a}`; }()), 'a => `${a}`');
check(template(1), 'x1y1z');
check(regexp().source, 'abc');
