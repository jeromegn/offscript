function check(ok) {
    if (!ok) throw new Error("unexpected UTF-8 decoding");
}
const dec = new TextDecoder();
const fatal = new TextDecoder("utf-8", {fatal:true});
const values = [
    [[0], "\x00"], [[127], "\x7f"], [[194, 128], "\x80"], [[195, 191], "ÿ"],
    [[196, 128], "Ā"], [[223, 191], "\u07ff"], [[224, 160, 128], "\u0800"],
    [[237, 159, 191], "\ud7ff"], [[238, 128, 128], "\ue000"],
    [[239, 191, 191], "\uffff"], [[240, 144, 128, 128], "\ud800\udc00"],
    [[244, 143, 191, 191], "\udbff\udfff"]
];
for (const [first, left] of values) {
    for (const [second, right] of values) {
        const bytes = first.concat(second);
        for (const size of [bytes.length + 7, 262144]) {
            const input = new Uint8Array(size);
            input.set(bytes.concat([128, 128]), 3);
            const src = input.subarray(3, 3 + bytes.length);
            check(fatal.decode(src) === left + right);
            for (let at = 0; at <= bytes.length; at++) {
                const before = dec.decode(src.subarray(0, at), {stream:true});
                check(before + dec.decode(src.subarray(at)) === left + right);
            }
        }
    }
}
for (const [bad, expected] of [
    [[192, 128, 194, 128], "��\x80"], [[195, 191, 193, 191], "ÿ��"],
    [[224, 159, 191], "���"], [[237, 160, 128], "���"],
    [[240, 143, 191, 191], "����"], [[244, 144, 128, 128], "����"],
    [[245, 128, 128, 128], "����"], [[248, 190, 154, 170], "����"],
    [[194], "�"], [[224, 162], "�"], [[240, 144, 128], "�"],
    [[223, 65, 194, 191], "�A¿"], [[238, 128, 65], "�A"],
    [[240, 144, 128, 65], "�A"]
]) {
    const input = new Uint8Array([195, 169, 97, ...bad, 128, 128]);
    const view = input.subarray(0, input.length - 2);
    check(dec.decode(view) === "éa" + expected);
    let rejected = false;
    try { fatal.decode(view); } catch (e) { rejected = e instanceof TypeError; }
    check(rejected);
}
check(fatal.decode(new Uint8Array([239, 187, 191, 195, 169])) === "é");
for (const count of [1, 2, 3, 7, 32, 63, 64, 65]) {
    const data = new Uint8Array(count + 2).fill(65);
    for (const lead of [192, 193]) {
        data.set([lead, 128], count);
        check(dec.decode(data) === "A".repeat(count) + "��");
    }
}
// Reusing a temporary must not overwrite a returned string, including
// after the slow path repairs a truncated final code point.
const encoder = new TextEncoder();
const retained = [];
for (const text of ["é".repeat(3072), "字".repeat(2048), "☀" + "x".repeat(5920), "x💬".repeat(1280)]) {
    const bytes = encoder.encode(text);
    retained.push([dec.decode(bytes), text]);
    const partial = new Uint8Array(bytes.length + 1);
    partial.set(bytes);
    partial[bytes.length] = 244;
    retained.push([dec.decode(partial), text + "\ufffd"]);
    bytes.fill(0);
}
for (const n of [6143, 6144, 6145, 4097, 4096, 4095, 128]) {
    const tmp = new Uint8Array(n).fill(195);
    for (let i = 1; i < n; i += 2) tmp[i] = 182;
    check(dec.decode(tmp) === "ö".repeat(n >> 1) + (n % 2 ? "\ufffd" : ""));
}
for (const [actual, original] of retained) check(actual === original);
console.log("packed UTF-8 passed");
