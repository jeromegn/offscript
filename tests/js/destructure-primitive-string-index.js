function show(label, value) {
    console.log(label + ": " + (typeof value === "string" ? JSON.stringify(value) + " " + value.length : String(value)));
}

const {0: c0, 1: c1} = "ab";
show("const numeric", c0 + c1);
let {'0': l0, '1': l1} = "xy";
show("let string keys", l0 + l1);
var {1: v1, length: vlen} = "pqr";
show("var", v1 + vlen);
const {[0]: comp0, [1 + 1]: comp2} = "abc";
show("computed", comp0 + comp2);
const {0: r0, ...rest} = "abc";
show("rest", r0 + JSON.stringify(rest));

let a0, a1;
({0: a0, '1': a1} = "mn");
show("assignment", a0 + a1);

function param({0: p0, 1: p1}) { return p0 + p1; }
show("param", param("hi"));
const arrowParam = ({2: z}) => z;
show("arrow param", arrowParam("xyz"));
function defaulted({0: d0} = "dflt") { return d0; }
show("default param", defaulted());

for (const {0: f0, 1: f1} of ["ab", "cd"]) show("for-of", f0 + f1);
let forInKeys = [];
for (const {0: k0} in {alpha: 1, beta: 2}) forInKeys.push(k0);
show("for-in", forInKeys.join(","));
let fo;
for ({0: fo} of ["q"]) show("for-of assign", fo);

// Non-canonical keys are not string indices; they resolve on String.prototype.
const {'00': n00, '01': n01, '-0': nneg, ' 0': nsp, '0 ': nsp2, '+0': nplus} = "ab";
show("non-canonical", [n00, n01, nneg, nsp, nsp2, nplus].map(String).join(","));
const {1.0: oneDot} = "ab";
show("1.0 literal", oneDot);

// Out-of-bounds keys fall through to String.prototype.
const {2: oob, 4294967295: big} = "ab";
show("out of bounds", String(oob) + "," + String(big));
String.prototype[5] = "proto5";
String.prototype[0] = "proto0";
const {5: inherited, 0: shadowed} = "ab";
show("inherited", inherited);
show("own shadows prototype", shadowed);
const {0: emptyProto} = "";
show("empty with proto", emptyProto);
delete String.prototype[5];
delete String.prototype[0];
const {0: empty0} = "";
show("empty", empty0);

// UTF-16 code units.
const {0: hi, 1: lo, length: emojiLength} = "\u{1F600}";
show("surrogate high", hi.charCodeAt(0).toString(16));
show("surrogate low", lo.charCodeAt(0).toString(16));
show("surrogate matches", hi === "\u{1F600}"[0] && lo === "\u{1F600}"[1]);
show("emoji length", emojiLength);
const {1: twoByte} = "aé中";
show("two-byte", twoByte === "é");

// A runtime-built (non-literal) string.
const built = ["he", "llo"].join("");
const {4: last, 0: first} = built;
show("built", first + last);
const s = "ab";
show("length", s.length);
show("method", s.charAt(1));

const {0: boxed} = new String("ab");
show("boxed", boxed);
