function check(ok) {
    if (!ok) throw new Error("unexpected encoded bytes");
}
const encoder = new TextEncoder();
const outputs = [];
for (const n of [0, 1, 47, 48, 64, 255, 256, 257, 1024, 1025, 4095, 4096, 4097, 20000]) {
    for (const [piece, bytes] of [
        ["a", [97]],
        ["é", [195, 169]],
        ["☀", [226, 152, 128]],
        ["😃", [240, 159, 152, 131]],
        ["\udc00", [239, 191, 189]],
        ["\ud800a", [239, 191, 189, 97]],
    ]) {
        const text = ("!" + piece.repeat(n) + "!").slice(1, -1);
        const out = encoder.encode(text);
        check(out.length === bytes.length * n && out.buffer.byteLength === out.length);
        for (let i = 0; i < out.length; i++) check(out[i] === bytes[i % bytes.length]);
        if (n === 255) outputs.push([out, bytes]);
    }
}
const inner = "π".repeat(1200);
const outer = "😃".repeat(800);
const output = encoder.encode({
    toString() {
        check(encoder.encode(inner).length === 2400);
        return outer;
    }
});
check(output.length === 3200 && output[0] === 240 && output[3199] === 131);
for (const [out, bytes] of outputs) {
    for (let i = 0; i < out.length; i++) check(out[i] === bytes[i % bytes.length]);
    out.fill(0);
}
check(encoder.encode("é")[0] === 195);
for (const input of ["", "é".repeat(256), "abc☀".repeat(31), "a💬b", "x\ud800", "\udfffZ", "Σ漢字"]) {
    const expected = encoder.encode(input);
    const exact = expected.length;
    for (const capacity of [0, Math.max(0, exact - 1), exact, input.length * 3, input.length * 4 + 1]) {
        const bytes = new Uint8Array(capacity + 11).fill(171);
        const view = bytes.subarray(4, 4 + capacity);
        const result = encoder.encodeInto(input, view);
        check(result.written <= capacity && result.read <= input.length);
        if (capacity >= exact) check(result.written === exact && result.read === input.length);
        const prefix = encoder.encode(input.slice(0, result.read));
        check(prefix.length === result.written);
        for (let i = 0; i < bytes.length; i++) {
            if (i >= 4 && i < 4 + prefix.length) check(bytes[i] === prefix[i - 4]);
            else check(bytes[i] === 171);
        }
    }
}
// A chosen prefix can end exactly on the first half of a surrogate pair.
// Keep byte offsets, partial results, and unwritten bytes independent.
function checkPrefix(input, capacity) {
    const expected = encoder.encode(input);
    let read = 0, written = 0;
    while (read < input.length) {
        const point = input.codePointAt(read);
        const width = point < 128 ? 1 : point < 2048 ? 2 : point < 65536 ? 3 : 4;
        if (written + width > capacity) break;
        written += width;
        read += point < 65536 ? 1 : 2;
    }
    const bytes = new Uint8Array(capacity + 12).fill(171);
    const view = bytes.subarray(7, capacity + 7);
    const result = encoder.encodeInto(input, view);
    check(result.read === read && result.written === written);
    for (let i = 0; i < bytes.length; i++) {
        const at = i - 7;
        check(bytes[i] === (at >= 0 && at < written ? expected[at] : 171));
    }
}
for (const n of [31, 32, 33, 63, 64, 65, 127, 128, 129, 511]) {
    for (const edge of ["💬", "\ud800", "é", "x"]) {
        const text = ("!" + (n % 2 ? "a" : "é").repeat(n - 1) + edge + "é💬☀".repeat(n) + "?").slice(1, -1);
        for (const cap of [3 * n - 1, 3 * n, 3 * n + 1, 3 * n + 3]) checkPrefix(text, cap);
    }
}
for (const piece of ["café", "é", "x💬", "☀A", "a", "\ud800", "πé\udfff"]) {
    const text = piece.repeat(135);
    const exact = encoder.encode(text).length;
    for (const cap of [63, 64, 65, 95, 96, 97, 127, 128, 129, 191, 192, 193, exact - 1, exact, exact + 1]) checkPrefix(text, cap);
}
// Adjacent Latin-1 units can require two, three, or four output bytes.
const paired = "aZxéøAÿ\x80".repeat(33);
const pairedBytes = [97, 90, 120, 195, 169, 195, 184, 65, 195, 191, 194, 128];
for (const tail of ["", "Z", "ÿ", "øZ", "\x80øZ"]) {
    const text = ("prefix" + paired + tail + "suffix").slice(6, -6);
    const encoded = encoder.encode(text);
    const expectedTail = encoder.encode(tail);
    check(encoded.length === pairedBytes.length * 33 + expectedTail.length);
    for (let i = 0; i < 33 * pairedBytes.length; i++) check(encoded[i] === pairedBytes[i % pairedBytes.length]);
    for (let i = 0; i < expectedTail.length; i++) check(encoded[pairedBytes.length * 33 + i] === expectedTail[i]);
    for (const capacity of [128, 129, 252, 253, encoded.length]) checkPrefix(text, capacity);
}
// Keep a split surrogate together even if each side was built separately.
function joinHalves(left, right) { return left + right; }
for (const n of [64, 257, 2048]) {
    const text = joinHalves("é".repeat(n) + "\ud83d", "\udcac" + "ÿ".repeat(n));
    for (let budget = 2 * n - 1; budget <= 2 * n + 6; budget++) checkPrefix(text, budget);
}
console.log("text encoder staging passed");
