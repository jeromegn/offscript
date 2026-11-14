var b = new ArrayBuffer(4); new Uint8Array(b)[0] = 7;
var c = structuredClone(b, {transfer:[b]}); console.log(b.byteLength, new Uint8Array(c)[0]);
try { structuredClone(function() {}); } catch (e) { console.log(e.name); }
