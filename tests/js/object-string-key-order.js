function check(value, label) { if (!value) throw new Error(label); }
// Integer keys (the string's indices, then other index-like keys in ascending
// order) precede length, which precedes the other string keys.
var string = new String('abc');
string[5] = 'de';
string.zz = 1;
string[3] = 'q';
var names = Object.getOwnPropertyNames(string).join(',');
check(names === '0,1,2,3,5,length,zz', 'own key order: ' + names);
check(Object.keys(string).join(',') === '0,1,2,3,5,zz', 'enumerable key order');
