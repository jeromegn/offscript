function equal(actual, expected) {
    if (actual !== expected) throw new Error(JSON.stringify(actual) + ' != ' + JSON.stringify(expected));
}
const encoder = new TextEncoder();
const decoder = new TextDecoder();
for (const [bytes, expected] of [
    [[], ''],
    [[0x41, 0, 0x7f], 'A\0\x7f'],
    [[0xef, 0xbb, 0xbf], ''],
    [[0xef, 0xbb, 0xbf, 0x41, 0xef, 0xbb, 0xbf], 'A\ufeff'],
    [[0x41, 0xc3, 0xa9, 0xe4, 0xb8, 0xad, 0xf0, 0x9f, 0x98, 0x80], 'Aé中😀'],
    [[0xed, 0xa0, 0x80, 0xc0, 0xaf], '\ufffd\ufffd\ufffd\ufffd\ufffd'],
    [[0xe1, 0x80, 0x41, 0xf0, 0x9f, 0x98], '\ufffdA\ufffd'],
]) {
    const input = new Uint8Array([0xff, ...bytes, 0xff]);
    equal(decoder.decode(input.subarray(1, bytes.length + 1)), expected);
}
const prefix = 'ASCII\0'.repeat(512);
equal(decoder.decode(encoder.encode(prefix)), prefix);
equal(decoder.decode(encoder.encode(prefix + 'é中\ud83d\ude00\ud800A\udc00')), prefix + 'é中😀\ufffdA\ufffd');
