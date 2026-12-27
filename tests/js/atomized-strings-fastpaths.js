function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error(msg + ": expected " + JSON.stringify(expected) + ", got " + JSON.stringify(actual));
  }
}

// 1. Atomized keys from Object.keys / for..in + literal equality + multi-shape slots
const shapeA = { type: "a-type", href: "a-href", class: "a-class", style: "a-style" };
const shapeB = { id: "b-id", rel: "b-rel", src: "b-src", type: "b-type" };
const keysA = Object.keys(shapeA);
assertEq(keysA[0] === "type", true, "Object.keys[0] === type");
assertEq(keysA[0] === "href", false, "Object.keys[0] === href (same len 4)");
assertEq(keysA[0] === "meta", false, "Object.keys[0] === meta (same len 4)");
assertEq(keysA[0] === "", false, "Object.keys[0] === empty");
assertEq(keysA[0] == "type", true, "Object.keys[0] == type");
assertEq(keysA[0] == "href", false, "Object.keys[0] == href");
assertEq(shapeA[keysA[0]], "a-type", "indexed read via Object.keys");
assertEq(shapeB[keysA[0]], "b-type", "indexed read on different shape via Object.keys");

let seenA = "";
for (const k in shapeA) {
  seenA += k + "=" + shapeA[k] + ";";
  if (k === "type") assertEq(shapeB[k], "b-type", "for-in key from A used on B");
  if (k === "href") assertEq(k === "type", false, "same-len atom mismatch");
}
assertEq(seenA, "type=a-type;href=a-href;class=a-class;style=a-style;", "for-in shapeA");

let seenB = "";
for (const k in shapeB) {
  seenB += k + "=" + shapeB[k] + ";";
  if (k === "type") assertEq(shapeA[k], "a-type", "for-in key from B used on A");
}
assertEq(seenB, "id=b-id;rel=b-rel;src=b-src;type=b-type;", "for-in shapeB");

// Cross-check eval raw StaticString literals against atomized Strings & canonical StaticStrings
if (typeof globalThis.eval === "function") {
  const indirect = globalThis.eval;
  const rawType = indirect('"type"');
  const rawHref = indirect('"href"');
  const rawEmpty = indirect('""');
  assertEq(keysA[0] === rawType, true, "atom String === eval raw StaticString");
  assertEq(rawType === keysA[0], true, "eval raw StaticString === atom String");
  assertEq(keysA[0] === rawHref, false, "atom String !== different eval raw StaticString");
  assertEq(rawType === "type", true, "eval raw StaticString === canonical literal");
  assertEq(rawHref === "type", false, "eval raw StaticString !== different canonical literal");
  assertEq(rawEmpty === "", true, "eval raw empty === empty");
  assertEq(indirect('(k) => k === "type"')(keysA[0]), true, "eval equal_literal true on atom String");
  assertEq(indirect('(k) => k === "href"')(keysA[0]), false, "eval equal_literal false on atom String");
  const evalSet = new Set([rawType, rawHref, "class", "style", "meta", "link"]);
  assertEq(evalSet.has(keysA[0]), true, "Set with raw eval key matches atom String");
  assertEq(evalSet.has("type"), true, "Set with raw eval key matches canonical StaticString");
  assertEq(evalSet.has("nope"), false, "Set with raw eval key rejects missing");
}

// 2. Map & Set across unindexed (<=3), small indexed (4..7, 16 buckets), and larger (>=8) tables
const set6 = new Set(["base", "meta", "link", "style", "script", "noscript"]);
const set7 = new Set(["key", "tagPosition", "tagPriority", "tagDuplicateStrategy", "innerHTML", "textContent", "processTemplateParams"]);
for (const k of ["base", "meta", "link", "style", "script", "noscript"]) {
  assertEq(set6.has(k), true, "set6 static hit " + k);
  assertEq(set6.has(k.slice(0, 1) + k.slice(1)), true, "set6 dynamic hit " + k);
}
for (const k of ["div", "span", "body", "head", "html", "href", "type"]) {
  assertEq(set6.has(k), false, "set6 miss " + k);
  assertEq(set6.has(k.slice(0, 1) + k.slice(1)), false, "set6 dynamic miss " + k);
}
const tagObj = {
  type: "application/json",
  innerHTML: "x",
  tagPosition: "head",
  crossorigin: "",
  textContent: "y",
  href: "/a.js",
};
let cfgHits = 0;
for (const prop in tagObj) {
  if (set7.has(prop)) cfgHits++;
}
assertEq(cfgHits, 3, "set7 for-in hits");
assertEq(set7.has("crossorigin"), false, "set7 same-len 11 miss");
assertEq(set7.has("cross" + "origin"), false, "set7 dynamic same-len 11 miss");
assertEq(set7.has("tag" + "Position"), true, "set7 dynamic hit");
assertEq(set7.has("tag" + "Priority"), true, "set7 dynamic hit 2");

// Map with dynamic String keys queried by StaticString & String, plus NaN/-0/empty/delete
const map7 = new Map();
map7.set(keysA[0], 10);
map7.set(keysA[1], 20);
map7.set(keysA[2], 30);
map7.set(keysA[3], 40);
map7.set("", 50);
map7.set(-0, 60);
map7.set(NaN, 70);
assertEq(map7.get("type"), 10, "map7 static get of atom key");
assertEq(map7.get("href"), 20, "map7 static get 2");
assertEq(map7.get("cl" + "ass"), 30, "map7 dynamic get");
assertEq(map7.get(""), 50, "map7 empty get");
assertEq(map7.get(0), 60, "map7 +0 matches -0");
assertEq(map7.get(NaN), 70, "map7 NaN matches NaN");
assertEq(map7.delete("href"), true, "map7 delete");
assertEq(map7.has("href"), false, "map7 deleted absent");
assertEq(map7.size, 6, "map7 size after delete");
map7.set("href", 22);
assertEq(map7.get(keysA[1]), 22, "map7 re-insert static, get by atom String");
assertEq([...map7.keys()].length, 7, "map7 iteration count");

// 3. Bulk StaticString & String JSON.stringify edge cases
assertEq(JSON.stringify(""), '""', "json static empty");
assertEq(JSON.stringify("a"), '"a"', "json static len 1");
assertEq(JSON.stringify("ab"), '"ab"', "json static len 2");
assertEq(JSON.stringify("abc"), '"abc"', "json static len 3");
assertEq(JSON.stringify("abcd"), '"abcd"', "json static len 4");
assertEq(JSON.stringify("abcdef0123456789"), '"abcdef0123456789"', "json static len 16");
assertEq(JSON.stringify("café"), '"café"', "json static latin1");
assertEq(JSON.stringify("héllo 世界!"), '"héllo 世界!"', "json static wide");
assertEq(JSON.stringify("a\"b\\c\nd\te\x00\x1f"), '"a\\"b\\\\c\\nd\\te\\u0000\\u001f"', "json static escapes");
assertEq(JSON.stringify("prefix-😀-suffix"), '"prefix-😀-suffix"', "json static paired surrogate");
assertEq(JSON.stringify("hi-\ud83d-lo-\ude00-end"), '"hi-\\ud83d-lo-\\ude00-end"', "json static lone surrogates");
assertEq(JSON.stringify("long-plain-ascii-prefix-then-\"quote\"-and-世界"), '"long-plain-ascii-prefix-then-\\"quote\\"-and-世界"', "json static prefix + escape + wide");
assertEq(JSON.stringify({ a: "plain", b: "café", c: "日本語", d: "x\"y", e: "" }), '{"a":"plain","b":"café","c":"日本語","d":"x\\"y","e":""}', "json object mixed StaticStrings");
assertEq(JSON.stringify("dyn-" + "plain"), '"dyn-plain"', "json dynamic ascii");
assertEq(JSON.stringify("dyn-" + "世界"), '"dyn-世界"', "json dynamic wide");

// 4. Flat string equality across lengths 0..20, first/mid/last diffs, slices, and wide chars
const litLengths = [
  "", "a", "ab", "abc", "abcd", "abcde", "abcdef", "abcdefg", "abcdefgh",
  "abcdefghi", "abcdefghij", "abcdefghijk", "abcdefghijkl", "abcdefghijklm",
  "abcdefghijklmn", "abcdefghijklmno", "abcdefghijklmnop", "abcdefghijklmnopq",
];
for (let len = 0; len < litLengths.length; len++) {
  const lit = litLengths[len];
  const dyn = ("Z" + lit + "Z").slice(1, 1 + len);
  const copy = lit.split("").join("");
  assertEq(dyn === lit, true, "slice === lit len " + len);
  assertEq(copy === dyn, true, "flat === slice len " + len);
  if (len >= 1) {
    const diffFirst = "X" + lit.slice(1);
    const diffLast = lit.slice(0, len - 1) + "Y";
    assertEq(diffFirst === lit, false, "diffFirst !== lit len " + len);
    assertEq(diffLast === lit, false, "diffLast !== lit len " + len);
    assertEq(diffFirst === dyn, false, "diffFirst !== slice len " + len);
    assertEq(diffLast === dyn, false, "diffLast !== slice len " + len);
  }
  if (len >= 3) {
    const mid = len >> 1;
    const diffMid = lit.slice(0, mid) + "Q" + lit.slice(mid + 1);
    assertEq(diffMid === lit, false, "diffMid !== lit len " + len);
    assertEq(diffMid === dyn, false, "diffMid !== slice len " + len);
  }
}
// Wide UTF-16 flat equality
const wideLit = "αβγδεζηθικλμ";
const wideSlice = ("Ω" + wideLit + "Ω").slice(1, 1 + wideLit.length);
assertEq(wideSlice === wideLit, true, "wide slice === wide lit");
assertEq((wideLit.slice(0, -1) + "ω") === wideLit, false, "wide diff last");
assertEq((wideLit.slice(0, 5) + "ω" + wideLit.slice(6)) === wideLit, false, "wide diff mid");
assertEq((wideLit.slice(0, 5) + "ω" + wideLit.slice(6)) === wideSlice, false, "wide diff mid vs slice");

print("atomized-strings-fastpaths ok");
