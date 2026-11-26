function assertEq(actual, expected, label) {
    if (actual !== expected) {
        throw new Error(label + ": expected " + JSON.stringify(expected) + ", got " + JSON.stringify(actual));
    }
}

// 1. Dynamic string key interning: canonical hits, non-canonical misses, runtime admission, StaticString keys
const obj = { alpha: 10, beta: 20, length: 30, className: "ok" };
const dynAlpha = "al" + "pha";
const dynBeta = "be" + "ta";
const dynLen = "len" + "gth";
assertEq(obj[dynAlpha], 10, "canon hit 1");
assertEq(obj[dynAlpha], 10, "canon hit 2 (length_box i31 cache)");
assertEq(dynAlpha.length, 5, "length still accurate after i31 hint cache");
assertEq(dynAlpha === "alpha", true, "equal_literal with i31 hint");
assertEq(dynAlpha === "beta", false, "equal_literal mismatch with i31 hint");
assertEq(obj[dynBeta], 20, "canon beta");
assertEq(obj[dynLen], 30, "canon length");
assertEq(obj.hasOwnProperty(dynAlpha), true, "hasOwnProperty with cached hint");
assertEq(obj.hasOwnProperty("no" + "pe"), false, "hasOwnProperty miss");

// Read .length BEFORE using string as key (preserves boxed length_box)
const preLenKey = "class" + "Name";
assertEq(preLenKey.length, 9, "pre-read length");
assertEq(obj[preLenKey], "ok", "lookup after pre-read length");
assertEq(obj[preLenKey], "ok", "repeated lookup after pre-read length");

// StaticString keys (including empty string and repeated lookups)
const staticKeys = ["alpha", "beta", "length", "className", ""];
const withEmpty = { "": 77, alpha: 10, beta: 20, length: 30, className: "ok" };
for (let r = 0; r < 5; r++) {
    assertEq(withEmpty[staticKeys[0]], 10, "static alpha");
    assertEq(withEmpty[staticKeys[1]], 20, "static beta");
    assertEq(withEmpty[staticKeys[2]], 30, "static length");
    assertEq(withEmpty[staticKeys[3]], "ok", "static className");
    assertEq(withEmpty[staticKeys[4]], 77, "static empty");
}

// Non-canonical dynamic keys: repeated reads/writes, negative cache invalidation after eval/new Function
const dict = {};
const nonCanon = [];
for (let i = 0; i < 40; i++) {
    const k = "non-canon-dynamic-key-" + i;
    nonCanon.push(k);
    dict[k] = i * 3;
}
for (let r = 0; r < 4; r++) {
    for (let i = 0; i < 40; i++) {
        assertEq(dict[nonCanon[i]], i * 3, "non-canon stored " + i);
        assertEq(dict["non-canon-dynamic-key-" + i], i * 3, "non-canon fresh " + i);
        assertEq(obj[nonCanon[i]], undefined, "non-canon miss on obj " + i);
    }
}

// Negative cache invalidation when a dynamic eval introduces a previously-absent canonical name
const lateKey = "late_eval_" + "introduced_name_f4";
assertEq(obj[lateKey], undefined, "lateKey misses before eval");
assertEq(obj[lateKey], undefined, "lateKey hits negative cache before eval");
if (typeof globalThis.eval === "function") {
    const indirect = globalThis.eval;
    const evalObj = indirect("({ late_eval_introduced_name_f4: 999 })");
    assertEq(evalObj[lateKey], 999, "lateKey resolves after eval links new canonical name");
    assertEq(evalObj["late_eval_" + "introduced_name_f4"], 999, "fresh lateKey resolves after eval");
}

// Mixed dictionary with both canonical and map-local keys (verifies fs_own_string_entry isolation)
const mixed = { alpha: 1 };
const localOnly = "very_long_map_local_key_" + "x".repeat(60);
mixed[localOnly] = 42;
assertEq(mixed[localOnly], 42, "long map-local key");
assertEq(mixed[dynAlpha], 1, "canonical key in mixed dict");
assertEq(mixed["missing_non_canon_key_f4"], undefined, "miss in mixed dict");
assertEq(mixed["missing_non_canon_key_f4"], undefined, "cached miss in mixed dict");

// UTF-16 & surrogate keys
const emojiKey = "key-" + "😀" + "-é";
dict[emojiKey] = 1234;
assertEq(dict["key-😀-é"], 1234, "utf16 key lookup");
assertEq(dict[emojiKey], 1234, "utf16 key repeat");

// Isolated surrogate code units are distinct keys even when they are
// produced by slicing a pair or carried across linked eval regions.
const astralKey = "😀";
const leadKey = "edge-" + astralKey.slice(0, 1);
const trailKey = "edge-" + astralKey.slice(1);
dict[leadKey] = 11;
dict[trailKey] = 22;
dict["edge-" + astralKey] = 33;
assertEq(dict["edge-\ud83d"], 11, "unpaired lead surrogate key");
assertEq(dict["edge-\ude00"], 22, "unpaired trail surrogate key");
assertEq(dict["edge-😀"], 33, "paired surrogate key");
if (typeof globalThis.eval === "function") {
    const indirect = globalThis.eval;
    assertEq(indirect("(key => ({ ['edge-\\ud83d']: 55 })[key])")(leadKey),
        55, "unpaired surrogate key across eval");
}

// 2. String concat & write edge cases: empty + StaticString, owner appends > 4, Latin-1 -> UTF-16 promotion, ropes, slices
const sEmpty1 = "" + "static-rhs";
const sEmpty2 = "static-lhs" + "";
assertEq(sEmpty1, "static-rhs", "empty + StaticString");
assertEq(sEmpty2, "static-lhs", "StaticString + empty");
assertEq("" + "x", "x", "empty + 1-char StaticString");
assertEq("x" + "", "x", "1-char StaticString + empty");

// Owner StringBytes append with pieces of lengths 1, 2, 3, 4, 5, 12, 30 and UTF-16 promotion
let acc = "start";
acc += "!"; // owner starts (len 6, cap 8)
const snap1 = acc;
acc += "ab"; // fits in 8
const snap2 = acc;
acc += "123456789012345678901234567890123456789012345678901234567890"; // triggers >64 owner buffer
const snap3 = acc;
acc += "<li class=\"item\">"; // owner StaticString append > 4
acc += ("dyn-" + "medium-piece"); // owner StringBytes append > 4
acc += "é"; // Latin-1 non-ASCII (drops ASCII flag, stays StringBytes)
const snap4 = acc;
acc += "😀"; // UTF-16 promotion (StringBytes -> StringChars)
assertEq(snap1, "start!", "snap1 immutable");
assertEq(snap2, "start!ab", "snap2 immutable");
assertEq(snap3.length, 68, "snap3 len");
assertEq(snap4.endsWith("dyn-medium-pieceé"), true, "snap4 latin1");
assertEq(acc.endsWith("dyn-medium-pieceé😀"), true, "acc utf16 promoted");

// Short concats of every combination (1..4 and >4, Latin-1 and UTF-16, slices)
const base = "0123456789abcdef";
for (let l = 1; l <= 6; l++) {
    for (let r = 1; r <= 6; r++) {
        const ls = base.slice(2, 2 + l);
        const rs = base.slice(5, 5 + r);
        assertEq((ls + rs).length, l + r, "slice+slice len " + l + "," + r);
        assertEq(ls + rs, base.substring(2, 2 + l) + base.substring(5, 5 + r), "slice+slice val");
    }
}
assertEq(("ab" + "😀").length, 4, "short ascii + emoji");
assertEq(("😀" + "ab").length, 4, "short emoji + ascii");

// Template literals & JSON roundtrip
const items = [];
for (let i = 0; i < 10; i++) items.push({ k: `k_${i}`, v: `${i}-é-😀` });
const round = JSON.parse(JSON.stringify(items));
assertEq(round.length, 10, "json len");
assertEq(round[7].k, "k_7", "json key");
assertEq(round[7].v, "7-é-😀", "json val");

console.log("leap-f4-strings ok");
