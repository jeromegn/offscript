// Merged continuations keep temporaries in Wasm locals, not the frame. Each
// activation, loop turn and handler must still see only its own values.
const tick = (value) => Promise.resolve(value);

// A getter re-enters the same function between a write and a read.
async function reenter(depth, box) {
  const mine = depth * 10;
  let seen = "-";
  if (depth > 0) {
    seen = mine + ":" + box.next(depth - 1);
    if (box.log.length > 1) seen += "!" + mine;
  }
  box.log.push(seen);
  return (await tick(seen)) + "/" + mine;
}

// Written in one arm, read in the other on the next turn of the loop.
async function carried(turns) {
  const out = [];
  let number = 0.5, flag = false, text;
  for (let i = 0; i < turns; i++) {
    if (i % 2) { out.push(number, flag, text); number += 1; }
    else { flag = !flag; text = "t" + i; if (i === 2) await null; }
  }
  return out.join();
}

// The catch and finally read what merged arms wrote before the throw.
async function handler(kind) {
  let state = "start", count = 0;
  const prefix = ["p", (() => { try { return kind; } finally { count++; } })()];
  try {
    state = "try";
    if (kind) {
      state = "arm"; count += 1;
      if (kind > 1) { state = "inner"; count += 1; null.missing; }
      if (kind === 1) throw state;
    }
    state = "end";
  } catch (error) {
    state += error === "arm" ? "=same" : ":" + error.constructor.name;
  } finally { count += 10; }
  return prefix.concat(state, count).join();
}

// Leaving a for-of from a merged arm closes the iterator exactly once.
async function closing(how) {
  let closed = 0;
  const items = { [Symbol.iterator]: () => ({ i: 0,
    next() { return { value: this.i++, done: this.i > 4 }; },
    return() { closed++; return {}; } }) };
  const run = async () => {
    outer: for (const a of [0, 1]) for (const b of items) {
      if (b === 1) {
        if (how === "break") break;
        if (how === "continue") continue outer;
        if (how === "return") return "R";
        if (how === "throw") throw "T";
        if (how === "await") await tick();
      }
    }
    return "end";
  };
  const result = await run().catch((error) => error);
  return how + result + closed;
}

// A hot call in a merged arm must follow a changed callee and shape.
async function hot(f, o, n) { if (n >= 0) { if (o) return f(o.v) + o.v; } return -1; }

async function main() {
  const box = { log: [], next(d) { const p = reenter(d, this); p.catch(() => {}); return this.log[this.log.length - 1]; } };
  console.log(await reenter(3, box), box.log.join(" "));
  console.log(await carried(6));
  for (const kind of [0, 1, 2]) console.log(await handler(kind));
  for (const how of ["break", "continue", "return", "throw", "await"]) console.log(await closing(how));
  let sum = 0;
  for (let i = 0; i < 3000; i++) sum += await hot((x) => x + 1, { v: i & 7 }, i);
  console.log(sum, await hot((x) => x + "s", { w: 0, v: "q" }, 1), await hot((x) => -x, { get v() { return 4; } }, 1));
  console.log(await hot(() => { throw 7; }, { v: 1 }, 1).catch((e) => "caught" + e), await hot(null, null, 1));
}
main();
