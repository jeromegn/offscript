function check(value, label) { if (!value) throw new Error(label); }

// Adding a named property to an array must not hide its dense elements from join or toString.
var a = [1, 2, 3];
a.foo = 1;
check(String(a) === '1,2,3', 'String(array) with a named property');
check(a.toString() === '1,2,3', 'toString with a named property');
check(a.join('-') === '1-2-3', 'join with a named property');

// Holes still read as empty elements, and named properties do not become elements.
var holes = [1, , 3];
holes.bar = 2;
check(holes.join() === '1,,3', 'holes with a named property');
check(holes.join('|') === '1||3', 'custom separator with holes and a named property');
