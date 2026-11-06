function check(value, label) { if (!value) throw Error(label); }
function make() { return /a+/g; }
var first = make(), second = make();
check(first !== second && first.source === 'a+' && first.flags === 'g', 'fresh literal');
first.lastIndex = 2;
check(second.lastIndex === 0 && second.test('baaa') && second.lastIndex === 4, 'independent state');
check(make().lastIndex === 0, 'cached program does not cache lastIndex');
function unicode() { return /\u{1f600}/u; }
check(unicode().test('😀') && unicode() !== unicode(), 'unicode pattern');
check(/x/mi.flags === 'im' && /(?:)/.source === '(?:)', 'flags and source');
print('direct regexp literals passed');
