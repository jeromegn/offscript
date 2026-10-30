function check(value, label) { if (!value) throw new Error(label); }

// JSON.parse and JSON.stringify are non-constructor, non-enumerable methods.
var parseDescriptor = Object.getOwnPropertyDescriptor(JSON, 'parse');
check(parseDescriptor.enumerable === false && parseDescriptor.writable === true && parseDescriptor.configurable === true, 'JSON.parse descriptor');
check(!JSON.parse.hasOwnProperty('prototype'), 'JSON.parse has no prototype');
check(JSON.stringify.name === 'stringify', 'JSON.stringify name');
check(Object.getOwnPropertyDescriptor(JSON, 'stringify').enumerable === false, 'JSON.stringify non-enumerable');
check(JSON[Symbol.toStringTag] === 'JSON', 'JSON @@toStringTag');

// Control characters use the short escapes of QuoteJSONString.
check(JSON.stringify('\b') === '"\\b"', 'escape backspace');
check(JSON.stringify('\t\n\f\r') === '"\\t\\n\\f\\r"', 'escape tab, newline, form feed, carriage return');
check(JSON.stringify('\u0001') === '"\\u0001"', 'other control characters use \\u escapes');
