// The code after await-free branches shares their Wasm function. Each async
// function here has a synchronous twin, which must give the same result.
const tick = (value) => Promise.resolve(value);
const boom = (message) => { throw new Error(message); };
const cases = [];
const inputs = [0, 1, 2, 3, 4, 5, 6, 7];

// Locals written in both arms, in one arm, and before the branch.
cases.push(["locals",
  async (n) => {
    let a, b = "b", c = n * 2;
    if (n & 1) { a = "odd"; c++; } else { a = "even"; }
    if (n & 2) b += a;
    if (n & 4) { if (n & 1) c = -c; else b = c; }
    return [a, b, c].join();
  },
  (n) => {
    let a, b = "b", c = n * 2;
    if (n & 1) { a = "odd"; c++; } else { a = "even"; }
    if (n & 2) b += a;
    if (n & 4) { if (n & 1) c = -c; else b = c; }
    return [a, b, c].join();
  }]);

// Operands below and at the top of the stack cross nested joins.
cases.push(["operands",
  async (n) => {
    const x = n & 1, y = n & 2, z = n & 4;
    return [n, x ? (y ? "xy" : 1.5) : z ? "z" : null, (x && y) || z, x || (y && z), (x ? y : z) ?? "n",
      { v: x ? [n] : { n } }.v?.n, `${x ? "t" : y}|${z ? n / 2 : ""}`].map(String).join();
  },
  (n) => {
    const x = n & 1, y = n & 2, z = n & 4;
    return [n, x ? (y ? "xy" : 1.5) : z ? "z" : null, (x && y) || z, x || (y && z), (x ? y : z) ?? "n",
      { v: x ? [n] : { n } }.v?.n, `${x ? "t" : y}|${z ? n / 2 : ""}`].map(String).join();
  }]);

// One dominator with several joins, some of which reach later ones.
cases.push(["switches",
  async (n) => {
    let out = "";
    outer: {
      switch (n) {
        case 0: out += "0";
        case 1: out += "1"; break;
        case 2: out += "2"; break outer;
        case 3: if (out) return "never"; out += "3";
        case 4: out += "4";
        default: out += "d"; if (n === 5) break outer; out += "e";
      }
      out += "after";
      if (n === 6) return out + "return";
    }
    return out + "end";
  },
  (n) => {
    let out = "";
    outer: {
      switch (n) {
        case 0: out += "0";
        case 1: out += "1"; break;
        case 2: out += "2"; break outer;
        case 3: if (out) return "never"; out += "3";
        case 4: out += "4";
        default: out += "d"; if (n === 5) break outer; out += "e";
      }
      out += "after";
      if (n === 6) return out + "return";
    }
    return out + "end";
  }]);

// A suspended arm enters the join from another function.
cases.push(["suspended",
  async (n) => {
    let state = "s" + n, seen = [];
    if (n & 1) { state += "a"; seen.push(await tick(state)); } else state += "b";
    if (n & 2) state += "c"; else state += "d";
    seen.push(state, (n & 4) ? await tick("w") : "x", state.length > 3 ? 1 : 2);
    return seen.join();
  },
  (n) => {
    let state = "s" + n, seen = [];
    if (n & 1) { state += "a"; seen.push(state); } else state += "b";
    if (n & 2) state += "c"; else state += "d";
    seen.push(state, (n & 4) ? "w" : "x", state.length > 3 ? 1 : 2);
    return seen.join();
  }]);

// A throw after a join reaches the handler of its own region.
cases.push(["handlers",
  async (n) => {
    let path = "";
    try {
      if (n & 1) path += "a"; else path += "b";
      try {
        if (n & 2) path += "c"; else path += "d";
        if (n & 4) boom("inner");
        path += "e";
      } catch (error) {
        if (n & 1) path += error.message; else path += "caught";
        if (n === 6) boom("again");
      } finally { path += (n & 2) ? "F" : "f"; }
      if (n === 3) boom("outer");
    } catch (error) { path += "O" + error.message; }
    return path;
  },
  (n) => {
    let path = "";
    try {
      if (n & 1) path += "a"; else path += "b";
      try {
        if (n & 2) path += "c"; else path += "d";
        if (n & 4) boom("inner");
        path += "e";
      } catch (error) {
        if (n & 1) path += error.message; else path += "caught";
        if (n === 6) boom("again");
      } finally { path += (n & 2) ? "F" : "f"; }
      if (n === 3) boom("outer");
    } catch (error) { path += "O" + error.message; }
    return path;
  }]);

// Joins within a cycle: values from the previous turn, and fresh bindings.
cases.push(["loops",
  async (n) => {
    const out = [], reads = [];
    let last = "-";
    for (let i = 0; i < 2 * n; i++) {
      let fresh;
      if (i % 2) fresh = i; else out.push(last);
      if (i % 3 === 0) { last = "l" + i; if (i === 6) continue; }
      reads.push(() => fresh);
      if (i === 11) break;
      if (i % 5 === 4) await null;
      out.push(fresh ? last : i);
    }
    return out.join() + "|" + reads.map((read) => read()).join();
  },
  (n) => {
    const out = [], reads = [];
    let last = "-";
    for (let i = 0; i < 2 * n; i++) {
      let fresh;
      if (i % 2) fresh = i; else out.push(last);
      if (i % 3 === 0) { last = "l" + i; if (i === 6) continue; }
      reads.push(() => fresh);
      if (i === 11) break;
      out.push(fresh ? last : i);
    }
    return out.join() + "|" + reads.map((read) => read()).join();
  }]);

// More joins than one function may hold.
cases.push(["budget",
  async (n) => {
    let s = "", t = 1;
    if (n & 1) s += "a"; else t += 1;
    if (n & 2) s += "b"; else t *= 3;
    if (n & 4) s += "c"; else t += 5;
    if (t & 1) s += "d"; else t *= 7;
    if (t & 2) s += "e"; else t += 11;
    if (t & 4) s += "f"; else t *= 13;
    if (t & 8) s += "g"; else t += 17;
    if (t > 50) { if (n & 1) s += "h"; else s += "i"; } else if (n & 2) s += "j";
    if (s.length > 3) s += t; else t = s;
    return s + ":" + t;
  },
  (n) => {
    let s = "", t = 1;
    if (n & 1) s += "a"; else t += 1;
    if (n & 2) s += "b"; else t *= 3;
    if (n & 4) s += "c"; else t += 5;
    if (t & 1) s += "d"; else t *= 7;
    if (t & 2) s += "e"; else t += 11;
    if (t & 4) s += "f"; else t *= 13;
    if (t & 8) s += "g"; else t += 17;
    if (t > 50) { if (n & 1) s += "h"; else s += "i"; } else if (n & 2) s += "j";
    if (s.length > 3) s += t; else t = s;
    return s + ":" + t;
  }]);

// The position of a call after a join is its own, not that of an arm's call.
async function located(n) {
  if (n) tick(n);
  else tick(0);
  boom("located");
}

async function main() {
  let failures = 0;
  // Enough rounds to reach the specialized code as well.
  for (let round = 0; round < 40; round++) {
    // Overlapping activations must not share their locals.
    const running = cases.map(([, run]) => inputs.map((n) => run(n)));
    for (let c = 0; c < cases.length; c++) {
      const [name, , twin] = cases[c];
      for (const n of inputs) {
        const actual = await running[c][n], expected = twin(n);
        if (actual !== expected && failures++ < 20) console.log(`${name}(${n}): ${actual} instead of ${expected}`);
      }
    }
  }
  const lines = [];
  for (const n of [0, 1]) {
    const { stack } = await located(n).catch((error) => error);
    const start = /located[^\n]*:(\d+):\d+/.exec(stack);
    if (start) lines.push(start[1]);
  }
  const source = lines.length && lines[0] !== lines[1];
  console.log(failures || source ? `failed ${failures} ${lines}` : "ok");
}
main();
