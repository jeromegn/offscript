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
console.log("text encoder staging passed");
