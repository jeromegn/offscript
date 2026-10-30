// Runtime paths whose `&&` / `||` guard an index, a cast, a call or a BigInt
// result. The wasm! DSL now evaluates the right operand only when needed, and
// lowers `if a && b` / `while a && b` to one branch per operand.
const out = [];
function t(name, f) {
  try { out.push(name + "=" + String(f())); } catch (e) { out.push(name + "!" + e.name); }
}

// Mixed BigInt/Number operands reach the "both BigInt" guards of the
// arithmetic and bitwise runtime helpers.
t("add", () => 1n + 2n);
t("sub", () => 5n - 2n);
t("mul", () => 3n * 4n);
t("div", () => 7n / 2n);
t("and", () => 6n & 3n);
t("shl", () => 1n << 4n);
t("addMixed", () => 1n + 1);
t("subMixed", () => 1n - 1);
t("mulMixed", () => 2 * 1n);
t("divMixed", () => 1 / 1n);
t("orMixed", () => 1n | 1);
t("ushr", () => 1n >>> 1n);
t("numbers", () => [7 - "2", 6 * "2", "9" / 3, 5 & "3"].join());

// Bounds guards on string data.
t("trim", () => JSON.stringify(["".trim(), "   ".trim(), " a ".trim(), "a ".trimEnd(), " a".trimStart()]));
t("codePoint", () => ["\ud800".codePointAt(0), "a\ud800".codePointAt(1), "😀".codePointAt(0)].join());
t("parseFloat", () => [parseFloat("I"), parseFloat("Infinit"), parseFloat("-Infinity"), parseFloat("1e")].join());
t("parseInt", () => [parseInt("0"), parseInt("0x"), parseInt("-0x1f"), parseInt("0x", 16)].join());
t("number", () => [Number("0"), Number("0x"), Number("0b"), Number("0o7"), Number("  0x10  ")].join());
t("bigint", () => [BigInt("0"), BigInt(" 0x10 "), BigInt("0b11")].join());
t("bigint0x", () => BigInt("0x"));
t("replace", () => ["abc".replace("b", "$<x>"), "abc".replace(/(?<x>b)/, "[$<x]"), "abc".replace(/b/, "$")].join("|"));

// Integer predicates guard conversions of non-finite values.
t("isInteger", () => [Number.isInteger(NaN), Number.isInteger(Infinity), Number.isInteger(-Infinity), Number.isInteger(2 ** 64), Number.isInteger(1.5)].join());
t("isSafe", () => [Number.isSafeInteger(2 ** 53), Number.isSafeInteger(2 ** 53 - 1), Number.isSafeInteger(-(2 ** 53) + 1), Number.isSafeInteger(Infinity)].join());

// Canonical numeric keys on typed arrays, and string exotic keys.
const ta = new Uint8Array(4);
t("typedKeys", () => [ta["-0"], ta["-"], ta["1."], ta["0"], ta["l"]].join());
t("stringKeys", () => ["abc"["l"], "abc"["le"], "abc"["length"]].join());

// Mapped arguments after defineProperty.
t("arguments", () => (function (a, b) {
  Object.defineProperty(arguments, "0", { value: 3 });
  Object.defineProperty(arguments, "1", { value: 4 });
  Reflect.set(arguments, "1", 7);
  return [a, b, arguments[0], arguments[1]].join();
})(1, 2));

// A Proxy descriptor trap that hides a key: enumerability is read only for
// a present descriptor.
const target = { a: 1, b: 2 };
const proxy = new Proxy(target, {
  getOwnPropertyDescriptor(t, k) { return k === "a" ? undefined : Reflect.getOwnPropertyDescriptor(t, k); },
});
t("proxyAssign", () => JSON.stringify(Object.assign({}, proxy)));
t("proxySpread", () => JSON.stringify({ ...proxy }));
t("proxyKeys", () => JSON.stringify(Object.keys(proxy)));

// Named groups that share a name, and RegExp.escape's character classes.
t("groups", () => JSON.stringify(["ab".match(/(?<x>a)|(?<x>b)/).groups, "b".match(/(?<x>a)|(?<x>b)/).groups]));
t("escape", () => [RegExp.escape("1a"), RegExp.escape("a-b"), RegExp.escape(" ")].join("|"));

console.log(out.join("\n"));
