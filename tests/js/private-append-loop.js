// An accumulator used only by discarded self-appends can grow privately.
// Every other access, including a captured or partially returned prefix,
// must still see an ordinary immutable string.
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label);
}

function combine(pieces) {
  let out = "";
  for (let i = 0; i < pieces.length; i++) {
    const piece = pieces[i];
    out += piece;
  }
  return out;
}

function repeatPiece(count, piece) {
  let out = "";
  for (let i = 0; i < count; i++) out += piece;
  return out;
}

const slice = ("..." + "payload" + "...").slice(3, -3);
for (const n of [0, 1, 2, 8, 9, 10, 73, 584, 585, 586, 1171, 9400]) {
  same(repeatPiece(n, slice), slice.repeat(n), "growth or rope fallback");
}
same(slice, "payload", "source slice");
const long = repeatPiece(586, slice);
const left = long + "L";
const right = long + "R";
same(long, slice.repeat(586), "chunk prefix");
same(left.slice(-8), "payloadL", "chunk left");
same(right.slice(-8), "payloadR", "chunk right");
same(repeatPiece(1100, "Ω水🚲"), "Ω水🚲".repeat(1100), "wide rollover");
const mixed = ["part", "-", "", "é", "𐐀", "中", "x".repeat(100), "tail"];
same(combine(mixed), mixed.join(""), "width changes");
same(combine(["<", "x", 0, 3n, true, null, undefined, ">"]), "<x03truenullundefined>", "coercions");
const prefix = combine(["alpha", "/", "beta", "/", "gamma", "12345678901234567890"]);
const first = prefix + "!";
const second = prefix + "?";
same(prefix, "alpha/beta/gamma12345678901234567890", "shared prefix");
same(first, prefix + "!", "first branch");
same(second, prefix + "?", "second branch");

function rows(keys, values) {
  let out = "";
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i];
    const value = values[i];
    out += "[" + key + "=" + value + "]";
  }
  return out;
}
let order = "";
const printable = {
  [Symbol.toPrimitive](hint) {
    order += hint;
    return combine(["n", "e", "sted"]);
  }
};
same(rows(["A", "B", "C", "D", "E"], ["1", "2", printable, "café", "Ω"]),
     "[A=1][B=2][C=nested][D=café][E=Ω]", "joined rows");
same(order, "default", "conversion count and hint");

// String hints and interleaved evaluation in template expressions must
// survive removal of the temporary list of parts.
function templates(values) {
  let out = "";
  for (let i = 0; i < values.length; i++) {
    const value = values[i];
    out += `${value},`;
    out += `(${value})`;
    out += `${value}=${i};`;
    out += `[${value}=${i}]`;
  }
  return out;
}
order = "";
same(templates(["x", printable]), "x,(x)x=0;[x=0]nested,(nested)nested=1;[nested=1]", "templates");
same(order, "string".repeat(4), "template hint");

function recover(pieces) {
  let out = "";
  for (let i = 0; i < pieces.length; i++) {
    const part = pieces[i];
    try {
      out += part;
    } catch (e) {
      if (!(e instanceof TypeError)) throw e;
      out += "!";
    }
  }
  return out;
}
same(recover(["a", "b", "c", Symbol(), "d"]), "abc!d", "throw before append");

function transactional(parts) {
  let out = "";
  for (let i = 0; i < parts.length; i++) {
    const field = parts[i];
    try {
      out += "<" + field + ">";
    } catch (e) {
      if (!(e instanceof TypeError)) throw e;
      out += "!";
    }
  }
  return out;
}
same(transactional(["a", "b", Symbol(), "c"]), "<a><b>!<c>", "failed row");

// The linked compiler expands the integer index conversion into a branch.
function cyclic(values, count) {
  let out = "";
  for (let i = 0; i < count; i++) out += values[i & 3];
  return out;
}
same(cyclic(["a", "b", "é", "Ω"], 4096), "abéΩ".repeat(1024), "indexed pieces");

function snapshots(parts) {
  const seen = [];
  let out = "";
  for (let i = 0; i < parts.length; i++) {
    seen.push(out);
    seen.push(out += parts[i]);
  }
  return seen.join("|");
}
same(snapshots(["a", "b", "c"]), "|a|a|ab|ab|abc", "observable appends");

function selfRead(count) {
  let out = "";
  for (let i = 0; i < count; i++) {
    out += "x";
    if (i === 2) out += out;
  }
  return out;
}
same(selfRead(4), "xxxxxxx", "second read of receiver");
console.log("ok");
