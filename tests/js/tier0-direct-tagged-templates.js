function check(value, label) { if (!value) throw Error(label); }
function tag(strings) { return strings; }
var sites = [];
function factory() { return function templateBody() { return tag`same${1}site`; }; }
var first = factory()();
for (var i = 0; i < 5; i++) sites.push(factory()());
for (var i = 0; i < sites.length; i++) check(sites[i] === first, 'site identity across promotion');
check(Object.isFrozen(first) && Object.isFrozen(first.raw), 'frozen');
check(first.join('|') === 'same|site' && first.raw.join('|') === 'same|site', 'contents');
var invalid = tag`\unicode`;
check(invalid[0] === undefined && invalid.raw[0] === '\\unicode', 'invalid escape');
var receiver = { prefix: 7, tag(strings, value) { return this.prefix + value; } };
check(receiver.tag`result${5}` === 12, 'tag receiver');
var escaped = tag`a\nb\u{1f600}`;
check(escaped[0] === 'a\nb😀' && escaped.raw[0] === 'a\\nb\\u{1f600}', 'raw and cooked');
var empty = tag``;
check(empty[0] === '' && empty.raw[0] === '', 'empty quasi');
print('direct tagged templates passed');
