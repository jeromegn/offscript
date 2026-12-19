function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + " mismatch");
}

// The var initializer runs even when the loop body never executes.
function minified(parts) {
  for (var out = "", i = 0; i < parts.length; ++i) out += parts[i];
  return out;
}
same(minified([]), "", "zero iterations");
same(minified(["a", "b", "é", "水", "🍐", 3, true]), "abé水🍐3true", "minified");

function conditional(run) {
  if (run) for (var out = "", i = 0; i < 2; ++i) out += i;
  return out + 1;
}
same(conditional(true), "011", "executed init");
same(Number.isNaN(conditional(false)), true, "skipped init");

function readFirst() {
  const first = out + 1;
  for (var out = "", i = 0; i < 2; ++i) out += i;
  return first;
}
same(Number.isNaN(readFirst()), true, "read before init");

function declaredTwice() {
  for (var out = "", i = 0; i < 2; ++i) out += i;
  var out = 41;
  return out + 1;
}
same(declaredTwice(), 42, "redeclared var");

function rows(values) {
  let out = "log: ";
  for (let i = 0; i < values.length; ++i) {
    const v = values[i];
    out = out + v + ";";
    out = out + "(" + v + ")";
    out = out + "{" + v + v + "}";
  }
  return out;
}
let hints = "";
const observable = { [Symbol.toPrimitive](hint) { hints += hint + " "; return "v"; } };
same(rows([]), "log: ", "literal seed");
same(rows(["1", 2, observable]), "log: 1;(1){11}2;(2){22}v;(v){vv}", "self assignment");
same(hints, "default ".repeat(4), "default conversions");
function separated(values) {
  let out = "";
  for (let i = 0; i < values.length; ++i) out += (i ? "," : "") + values[i];
  return out;
}
same(separated(["aa", "bb", 7, "香"]), "aa,bb,7,香", "conditional separator");

function templates(values) {
  let out = "";
  for (let i = 0; i < values.length; ++i) {
    const v = values[i];
    try {
      out += `<div class="${v}"><span id="${i}">${v}</span><b>${v}</b></div>`;
    } catch (error) {
      if (!(error instanceof TypeError)) throw error;
      out += "!";
    }
  }
  return out;
}
function line(value, i) {
  return '<div class="' + value + '"><span id="' + i + '">' + value + '</span><b>' + value + '</b></div>';
}
hints = "";
same(templates(["a", "b", observable, Symbol(), "é", "Ω"]),
     line("a", 0) + line("b", 1) + line("v", 2) + "!" + line("é", 4) + line("Ω", 5),
     "transactional template");
same(hints, "string ".repeat(3), "template conversions");

const values = [];
const expected = [];
for (let i = 0; i < 302; i++) {
  const v = i === 300 ? "z".repeat(133) : i === 301 ? "🍵" : "é" + (i % 13);
  values.push(v);
  expected.push(line(v, i));
}
const joined = templates(values);
const branch = joined + "!";
same(joined, expected.join(""), "template growth and rollover");
same(branch, expected.join("") + "!", "post-loop alias");

function exposed(values) {
  const saved = [];
  for (var out = "x", j = 0; j < values.length; j++) {
    const v = values[j];
    out += `<${v}>${v}</${v}>`;
    saved.push(out);
  }
  return saved;
}
const prior = exposed(["a", "b", "c", "d"]);
same(prior[1], "x<a>a</a><b>b</b>", "published middle string");
same(prior[3], "x<a>a</a><b>b</b><c>c</c><d>d</d>", "published end string");
console.log("ok");
