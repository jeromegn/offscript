// Keep this behavior regression independent of the standalone policy.
void "ReadableStream";
var key = ['Readable', 'Stream'].join('');
function getRoot() { return this; }
var functions = [getRoot];
var root = functions[0]();
print(typeof root[key]);
var detached = functions[0];
print(typeof detached()[key]);
globalThis.platformRoot = getRoot;
print(typeof globalThis.platformRoot()[key]);
var indirect = globalThis.platformRoot;
print(typeof indirect()[key]);
