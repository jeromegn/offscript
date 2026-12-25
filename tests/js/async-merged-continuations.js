// The await-free branches of an async function share one Wasm function.
// Handlers, suspension points, joins and loop heads must still separate it.
const log = [];
const tick = (value) => new Promise((resolve) => resolve(value));
function fail(message) { throw new Error(message); }

// Nested branches: every arm, before and after a suspension.
async function branches(n, box) {
  let out = "s";
  if (n > 0) {
    out += "a";
    if (n > 1) { out += "b"; if (n > 2) { out += await tick("c"); out += box.x; } else out += "d"; }
    else out += box.x;
  } else if (n < 0) { return out + "neg"; }
  out += box.y && n ? "Y" : box.x ?? "none";
  switch (n) {
    case 0: out += "0";
    case 1: out += "1"; break;
    case 2: return out + "two";
    default: out += "*";
  }
  return out;
}

// A throw reaches the handler of its own region, never a neighbour's.
async function regions(n) {
  const path = [];
  try {
    if (n === 0) fail("outer");
    path.push("before");
    try {
      if (n === 1) { if (path.length) fail("inner"); }
      else if (n === 2) await Promise.reject(new Error("rejected"));
      else if (n === 3) return "returned " + path;
      path.push("body");
    } catch (error) {
      path.push("C:" + error.message);
      if (n === 1) { if (path.length === 2) fail("from catch"); }
    } finally {
      path.push("F");
      if (n === 4) fail("from finally");
    }
    path.push("after");
  } catch (error) { path.push("O:" + error.message); }
  if (n === 5) { if (path.length) fail("unhandled " + path); }
  return path.join();
}

// A temporary is fresh in each iteration, and lives across an await.
async function loops(limit) {
  const reads = [];
  const out = [];
  for (let i = 0; i < limit; i++) {
    let fresh;
    var kept;
    if (i % 3 === 0) { fresh = i * 2; if (i) kept = i; }
    if (i === 4) continue;
    if (i % 2) { await null; out.push(fresh + "/" + kept); }
    else out.push(fresh ?? "-");
    reads.push(() => fresh);
    if (i === 6) break;
  }
  return out.join() + "|" + reads.map((read) => read()).join();
}

// A loop that never repeats has a head with one way in.
async function once(value) {
  while (true) { if (value) { value += 1; if (value > 5) return "big" + value; } break; }
  do { value++; } while (false);
  return "small" + value;
}

// Operands stay on the stack across merged and suspended edges.
async function operands(a, b) {
  return [a, b ? (a ? "ab" : "b") : "-", (await tick(a)) ? (b ? 1 : 2) : 3, a || b, a && b].join(":");
}

async function deep(n) { if (n >= 0) { if (n % 2) return deep(n + 1); else return deep(n + 1); } }

async function located(kind) {
  if (kind) {
    if (kind > 1) {
      return fail("second");
    }
    return fail("first");
  }
}

async function order(name, turns) {
  log.push(name + "0");
  for (let i = 1; i <= turns; i++) {
    if (i % 2) { if (name) await null; } else await tick();
    log.push(name + i);
  }
}

async function main() {
  for (let round = 0; round < 40; round++) {
    const lines = [];
    const box = round % 2 ? { x: 7, y: 1 } : { y: 0, x: 7 };
    for (const n of [-1, 0, 1, 2, 3]) lines.push(await branches(n, box));
    for (let n = 0; n < 6; n++) lines.push(await regions(n).catch((error) => "R:" + error.message));
    lines.push(await loops(9), await once(0), await once(3), await once(8));
    for (const [a, b] of [[0, 0], [0, 1], [1, 0], [1, 1]]) lines.push(await operands(a, b));
    if (round < 2 || round > 37) console.log(lines.join("\n"));
  }
  // A getter that throws in a merged part, and one that changes a local.
  const failing = await branches(1, { get x() { return fail("getter"); } }).catch((e) => e.message);
  console.log(failing);
  console.log(await deep(0).catch((error) => error.constructor.name));
  // Each call keeps its own position, where the harness records positions.
  const lines = [];
  for (const kind of [1, 2]) {
    const { stack } = await located(kind).catch((error) => error);
    const at = /located[^\n]*:(\d+):\d+/.exec(stack);
    if (at) lines.push(+at[1]);
  }
  console.log(!lines.length || lines[0] - lines[1] === 2 ? "located" : lines.join());
  await Promise.all([order("a", 4), order("b", 3), order("c", 4)]);
  console.log(log.join());
}
main();
