// Standalone selection policy cases; each case is also compiled separately.
// CASE identifier
console.log(URL.name, ReadableStream.name, fetch.name, structuredClone.name, TextEncoder.name, TextDecoder.name);
// END
// CASE typeof
console.log(typeof URL, typeof ReadableStream, typeof fetch, typeof structuredClone, typeof TextEncoder, typeof TextDecoder);
// END
// CASE global-property
console.log(typeof globalThis.URL, typeof globalThis.ReadableStream, typeof globalThis.fetch, typeof globalThis.structuredClone, typeof globalThis.TextEncoder, typeof globalThis.TextDecoder);
// END
// CASE this-property
console.log(typeof this.URL, typeof this.ReadableStream, typeof this.fetch, typeof this.structuredClone, typeof this.TextEncoder, typeof this.TextDecoder);
// END
// CASE literal-key
console.log(typeof globalThis['URL'], typeof globalThis['ReadableStream'], typeof globalThis['fetch'], typeof globalThis['structuredClone'], typeof globalThis['TextEncoder'], typeof globalThis['TextDecoder']);
// END
// CASE template-key
console.log(typeof globalThis[`URL`], typeof globalThis[`ReadableStream`], typeof globalThis[`fetch`], typeof globalThis[`structuredClone`], typeof globalThis[`TextEncoder`], typeof globalThis[`TextDecoder`]);
// END
// CASE string-table
var policyKeys = ['URL', 'ReadableStream', 'fetch', 'structuredClone', 'TextEncoder', 'TextDecoder'];
console.log(...policyKeys.map(k => typeof globalThis[k]));
// END
// CASE destructure
var {URL: policyU, ReadableStream: policyS, fetch: policyF, structuredClone: policyC, TextEncoder: policyE, TextDecoder: policyD} = globalThis;
console.log(typeof policyU, typeof policyS, typeof policyF, typeof policyC, typeof policyE, typeof policyD);
// END
// CASE runtime-key
console.log(typeof globalThis['U'+'RL'], typeof globalThis['Readable'+'Stream'], typeof globalThis['fet'+'ch'], typeof globalThis['structured'+'Clone'], typeof globalThis['Text'+'Encoder'], typeof globalThis['Text'+'Decoder']);
// END
// CASE enumeration
console.log(Object.getOwnPropertyNames(globalThis).includes('U'+'RL'));
// END
// CASE with
var policyBox = {};
with (policyBox) { console.log(typeof globalThis['U'+'RL']); }
// END
