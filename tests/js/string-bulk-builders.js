// Accumulators that a loop appends rows to and flushes on another path
// (src/string_builders.rs). Run with OFFSCRIPT_STRING_OPT=1 and without.
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ": " + String(actual).slice(0, 80) + " / " + String(expected).slice(0, 80));
}
const none = [""].join("");
const list = Array.isArray;

// The split-number representation stores each local in two Wasm locals.
// Exercise the guarded append through several buffer rotations and verify
// that neither the prefix nor a previous result changes on a later call.
const heading = 'id,name\n';
function exportRows(rows) {
  let text = heading;
  for (let i = 0; i < rows.length; ++i) {
    const row = rows[i];
    if (typeof row === "string") text += row;
  }
  return text;
}
const manyRows = Array.from({length: 1024}, (_, i) => i + ",René\n");
const expectedRows = heading + manyRows.join("");
const firstExport = exportRows(manyRows);
for (let i = 0; i < 12; ++i) same(exportRows(manyRows), expectedRows, "rotate chunks");
same(exportRows([]), heading, "no iterations");
same(exportRows([3, {}, null, undefined, ""]), heading, "no rows");
manyRows.push(null, "\ud83d", "\ude01", "尾", "z".repeat(2048));
same(exportRows(manyRows), expectedRows + "😁尾" + "z".repeat(2048), "wide and long rows");
same(firstExport, expectedRows, "previous result");

// Return one string, or an array when a row is not a string.
function render(rows) {
  let parts, text = none;
  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    if (row == null) continue;
    if (typeof row === "string") text = text + row;
    else {
      if (!parts) parts = [];
      if (text) parts.push(text);
      text = none;
      if (list(row)) parts.push(render(row));
      else parts.push(row);
    }
  }
  if (parts) {
    if (text) parts.push(text);
    return parts;
  }
  return text;
}

// The model never appends to a growing string.
function model(rows) {
  const parts = [];
  let run = [], split = false;
  const flush = () => { const s = run.join(""); if (s) parts.push(s); run = []; };
  for (const row of rows) {
    if (row == null) continue;
    if (typeof row === "string") run.push(row);
    else { split = true; flush(); parts.push(list(row) ? model(row) : row); }
  }
  if (!split) return run.join("");
  flush();
  return parts;
}

function units(text) {
  let hash = text.length;
  for (let i = 0; i < text.length; i++) hash = (hash * 31 + text.charCodeAt(i)) | 0;
  return hash;
}
const flat = value => list(value) ? value.map(flat).join("|") : String(value);

const a = n => "abcdefghijklmnopqrstuvwxyz0123456789".repeat(Math.ceil(n / 36)).slice(0, n);
const cases = [
  [], [""], ["", "", "x"], ["x"], [null, "a", undefined, "b"],
  [a(40), a(24)], [a(40), a(25)], [a(63), "1", "2"], [a(300), "tail"],
  Array.from({ length: 50 }, (_, i) => "<li>" + i + "</li>"),
  Array.from({ length: 200 }, (_, i) => a(i)),
  // Around the row and chunk limits.
  [a(1023), a(1), a(1024), a(1025), a(2), a(4096), a(3)],
  [a(1000), a(1000), a(1000), a(1000), a(96), a(1), a(4000)],
  // Widths can change at any row.
  [a(70), "é".repeat(40), a(70), "\xff", "z"],
  [a(70), "水", a(70), "é", a(70), "\ud83c", "\udf50", a(90)],
  ["水".repeat(80), a(70), a(70), "\0", "\ud800"],
  [a(80), 7, a(80), a(80), true, a(10), [a(90), a(90), ["x", 1]], "end"],
];

function check(round) {
  for (let i = 0; i < cases.length; i++) {
    const actual = flat(render(cases[i])), expected = flat(model(cases[i]));
    same(actual.length, expected.length, "length " + i + " in round " + round);
    same(units(actual), units(expected), "units " + i);
    same(actual, expected, "text " + i);
  }
}

// A string that was handed out must not see later appends, and the text it
// came from must not see writes through the string.
function aliases(rows, seen) {
  let text = none;
  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    if (typeof row === "string") text += row;
    else seen.push(text);
  }
  return text;
}
function checkAliases() {
  const seen = [];
  const text = aliases([a(70), a(50), 0, "one", 0, a(200), 0, 0, "x"], seen);
  const extended = seen[0] + "!!", again = seen[0] + "??";
  same(seen[0], a(70) + a(50), "first alias");
  same(seen[1], seen[0] + "one", "second alias");
  same(seen[2], seen[1] + a(200), "third alias");
  same(seen[3], seen[2], "unchanged alias");
  same(text, seen[2] + "x", "final text");
  same(extended.slice(-3) + again.slice(-3), text[119] + "!!" + text[119] + "??", "separate ends");
}

// A conversion runs once, in order, and a throw leaves the text alone.
function convert(rows, log) {
  let text = "";
  for (let i = 0; i < rows.length; i++) {
    try {
      if (i % 5 === 4) text = text + rows[i] + ":" + rows[i] + ";";
      else text = text + rows[i];
    } catch (error) {
      log.push(error === stop ? "stop" : error.name, text.length);
    }
  }
  return text;
}
const stop = {};
function checkConversions() {
  let hints = "", failures = 0;
  const value = { [Symbol.toPrimitive](hint) { hints += hint[0]; return 5; } };
  const failing = { valueOf() { if (++failures % 2) throw stop; return "ok"; } };
  const log = [];
  const text = convert([a(70), a(70), value, failing, value, failing, Symbol.iterator, a(70), null, failing, 1.5, -0, 12n], log);
  same(text, a(70) + a(70) + "5" + "5:5;" + "ok" + a(70) + "null" + "1.5" + "0" + "12", "converted");
  same(hints, "ddd", "hints");
  same(log.join(), "stop,141,TypeError,147,stop,221", "caught");
}

// The same without a read next to the append: the handler continues with
// whatever the throwing addition left behind.
function quiet(rows, seen) {
  let text = "";
  for (let i = 0; i < rows.length; i++) {
    try {
      if (rows[i] === 0) { seen.push(text); text = ""; }
      else text = text + rows[i] + ":" + rows[i] + ";";
    } catch (error) {}
  }
  return text;
}
function checkCaught() {
  let calls = 0;
  const second = { toString() { if (++calls % 2 === 0) throw stop; return "lost"; } };
  const seen = [];
  const text = quiet([a(70), second, "b", 8, second, 0, "c", a(40), Symbol.iterator, a(1100), second, "é", "水", "d"], seen);
  same(seen.join(), a(70) + ":" + a(70) + ";b:b;8:8;", "flushed after a throw");
  same(text, ["c", a(40), a(1100), "é", "水", "d"].map(row => row + ":" + row + ";").join(""), "kept after a throw");
}

// Both sides start as numbers, or the text starts undefined.
function sums(rows) {
  let total;
  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    if (typeof row === "string") total = total + row;
    else total = row;
  }
  return total;
}

function nested(outer, inner) {
  const pages = [];
  for (let i = 0; i < outer; i++) {
    let text = none;
    for (let j = 0; j < inner; j++) {
      const row = "<" + i + "." + j + ">" + "é".repeat(j & 1);
      if (typeof row === "string") text += row;
    }
    pages.push(text);
  }
  return pages;
}

// Elements around rows of growing size, so the closing join sees prefixes,
// contents and names of every width and length.
function element(name, props, content) {
  let head = "<" + name;
  for (const key in props) {
    const value = props[key];
    if (value != null) head = value === true ? head + " " + key : head + " " + key + '="' + (value + none) + '"';
  }
  const tail = "</" + name + ">", open = head + ">";
  if (typeof content !== "string") return [open, content, tail];
  return open + content + tail;
}
function checkElements() {
  for (const size of [0, 1, 20, 31, 32, 40, 63, 64, 200, 1023, 1024, 1025, 3000]) {
    for (const fill of ["a", "é", "水"]) {
      const content = render([fill.repeat(size), a(size)]);
      for (const name of ["p", "article", "é", "水", "x".repeat(300)]) {
        const actual = element(name, { id: size, hidden: true, title: fill + "t", skip: null }, content);
        const expected = ["<", name, ' id="', String(size), '" hidden title="', fill, 't">', content, "</", name, ">"].join("");
        same(actual, expected, "element " + size);
        const outer = element("div", null, actual);
        same(outer, ["<div>", expected, "</div>"].join(""), "outer element " + size);
      }
    }
  }
}

function* suspended(rows) {
  let text = none;
  for (const row of rows) {
    if (typeof row === "string") text += row;
    else yield text;
  }
  return text;
}

for (let round = 0; round < 60; round++) {
  check(round);
  checkAliases();
  for (let i = 0; i < 8; i++) { checkConversions(); checkCaught(); }
  same(sums([1, a(80), a(80)]), 1 + a(80) + a(80), "number first");
  same(sums([a(80)]), "undefined" + a(80), "undefined first");
  same(sums([1, 2, 3]), 3, "numbers");
  const pages = nested(4, 40);
  same(pages.length, 4, "pages");
  for (let i = 0; i < 4; i++) {
    same(pages[i], Array.from({ length: 40 }, (_, j) => `<${i}.${j}>${"é".repeat(j & 1)}`).join(""), "page " + i);
  }
  const it = suspended([a(80), a(80), 0, "b", 0, a(90)]);
  same(it.next().value, a(80) + a(80), "yielded");
  same(it.next().value, a(80) + a(80) + "b", "yielded again");
  same(it.next().value, a(80) + a(80) + "b" + a(90), "returned");
}
for (let round = 0; round < 6; round++) checkElements();

// The length limit still throws, and the text before it survives.
function overflow(row, count) {
  let text = none, caught = 0;
  for (let i = 0; i < count; i++) {
    try {
      if (typeof row === "string") text += row;
    } catch (error) {
      if (!(error instanceof RangeError)) throw error;
      caught++;
    }
  }
  return [text.length, caught];
}
{
  // Reuse both halves of a rope instead of allocating a 256 MiB fixture.
  let large = "x".repeat(1024);
  for (let i = 0; i < 18; ++i) large = large + large;
  const [length, caught] = overflow(large, 9);
  same(length % 2 ** 28, 0, "whole rows");
  same(length / 2 ** 28 + caught, 9, "each row appended or refused");
  same(caught > 0, true, "limit reached");
}
console.log("ok");
