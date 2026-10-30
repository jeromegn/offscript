function check(value, label) { if (!value) throw new Error(label); }

// JSON.rawJSON and JSON.isRawJSON.
var raw = JSON.rawJSON('"foo"');
check(Object.getPrototypeOf(raw) === null, 'rawJSON has null prototype');
check(raw.rawJSON === '"foo"', 'rawJSON value');
check(Object.isFrozen(raw), 'rawJSON object is frozen');
check(JSON.isRawJSON(raw) === true, 'isRawJSON on rawJSON object');
check(JSON.isRawJSON({ rawJSON: '1' }) === false, 'isRawJSON ignores plain objects');
check(JSON.isRawJSON(1) === false, 'isRawJSON on primitive');
check(JSON.stringify({ x: JSON.rawJSON(1), y: [JSON.rawJSON(null), JSON.rawJSON('"1"')] }) === '{"x":1,"y":[null,"1"]}', 'rawJSON stringifies raw text');
var threw = false;
try { JSON.rawJSON(' 1'); } catch (error) { threw = error instanceof SyntaxError; }
check(threw, 'rawJSON rejects leading whitespace');
threw = false;
try { JSON.rawJSON('[1]'); } catch (error) { threw = error instanceof SyntaxError; }
check(threw, 'rawJSON rejects objects');
threw = false;
try { JSON.rawJSON(''); } catch (error) { threw = error instanceof SyntaxError; }
check(threw, 'rawJSON rejects empty text');
