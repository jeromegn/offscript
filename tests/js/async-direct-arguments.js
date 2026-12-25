// The first continuation takes the call's own values as Wasm parameters when
// only it reads them, and keeps them in the frame otherwise.
const tick = (value) => Promise.resolve(value);

// Read only before the first await, only after it, on both sides, never.
async function before(a) { const n = arguments.length; await null; return n; }
async function after(a) { await null; return [arguments.length, arguments[1], a].join(); }
async function both(a) { arguments[0] = "w"; const n = arguments.length; await null; return [n, arguments[0], a].join(); }
async function unused() { await null; return "none"; }

// Read in one arm only, in a catch, in a loop, and through an arrow.
async function arm(n) { if (n) { if (n > 1) return arguments.length; await null; } else return this.tag; return arguments[1]; }
async function caught(n) {
  try {
    if (n) throw arguments[1];
    await null;
    null.x;
  } catch (e) {
    return [String(e.name ?? e), arguments.length, this.tag].join();
  }
}
async function looped() { let out = ""; for (let i = 0; i < arguments.length; i++) { out += this.tag + arguments[i]; if (i === 1) await null; } return out; }
async function lexical() { const read = () => this.tag + arguments[0]; await null; return read(); }
async function closed(a) { const read = () => a; a = await tick(a + 1); return read() + a; }

// Defaults, patterns and rest parameters run before the first await, and a
// throw there rejects rather than throwing at the call.
async function defaults(a, b = a + 1, { c = b + 1, ...rest } = {}, ...more) { await null; return [a, b, c, Object.keys(rest), more.length].join("|"); }
async function throwing(a = (() => { throw "default"; })()) { return a; }

// An untouched receiver, a sloppy primitive one, and home objects.
async function sloppy() { const t = typeof this; await null; return t + typeof this; }
async function strict() { "use strict"; const t = typeof this; await null; return t + typeof this; }
class Base { async m(x) { return "base" + x + this.tag; } }
class Derived extends Base {
  tag = "D"; #p = 4;
  async m(x) { const first = await super.m(x); return first + (await super.m(x + 1)) + this.#p; }
}

// More live values than one 64-bit word, each read on one side of a throw.
const total = (...items) => items.reduce((sum, item) => sum + item.a, 0);
async function wide(x) {
  // Use distinct bindings so each reference has its own lifetime.
  let [
    v0, v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14, v15, v16, v17, v18, v19,
    v20, v21, v22, v23, v24, v25, v26, v27, v28, v29, v30, v31, v32, v33, v34, v35, v36, v37,
    v38, v39, v40, v41, v42, v43, v44, v45, v46, v47, v48, v49, v50, v51, v52, v53, v54, v55,
    v56, v57, v58, v59, v60, v61, v62, v63, v64, v65, v66, v67, v68, v69, v70, v71, v72, v73,
    v74, v75, v76, v77, v78, v79, v80, v81, v82, v83, v84, v85, v86, v87, v88, v89, v90, v91,
    v92, v93, v94, v95, v96, v97, v98, v99, v100, v101, v102, v103, v104, v105, v106, v107,
    v108, v109, v110, v111, v112, v113, v114, v115, v116, v117, v118, v119, v120, v121, v122,
    v123, v124, v125, v126, v127, v128, v129, v130, v131, v132, v133, v134, v135, v136, v137,
    v138, v139
  ] = Array.from({ length: 140 }, (_, i) => ({ a: x + i }));
  let sum = 0;
  for (let turn = 0; turn < 3; turn++) {
    try {
      if (turn === 1) await Promise.reject(0); else await tick(turn);
      sum += total(
        v1, v3, v5, v7, v9, v11, v13, v15, v17, v19, v21, v23, v25, v27, v29, v31, v33, v35,
        v37, v39, v41, v43, v45, v47, v49, v51, v53, v55, v57, v59, v61, v63, v65, v67, v69,
        v71, v73, v75, v77, v79, v81, v83, v85, v87, v89, v91, v93, v95, v97, v99, v101, v103,
        v105, v107, v109, v111, v113, v115, v117, v119, v121, v123, v125, v127, v129, v131,
        v133, v135, v137, v139
      );
    } catch {
      sum += total(
        v0, v2, v4, v6, v8, v10, v12, v14, v16, v18, v20, v22, v24, v26, v28, v30, v32, v34,
        v36, v38, v40, v42, v44, v46, v48, v50, v52, v54, v56, v58, v60, v62, v64, v66, v68,
        v70, v72, v74, v76, v78, v80, v82, v84, v86, v88, v90, v92, v94, v96, v98, v100, v102,
        v104, v106, v108, v110, v112, v114, v116, v118, v120, v122, v124, v126, v128, v130,
        v132, v134, v136, v138
      );
      v63 = { a: 1000 }; v64 = { a: 2000 };
    } finally { sum += v127.a + v128.a; }
  }
  return sum;
}

async function main() {
  const o = { tag: "T", arm, caught, looped, lexical };
  for (let round = 0; round < 40; round++) {
    const out = [await before(1, 2), await after(1, 2), await both(1, 2), await unused(1),
      await o.arm(0), await o.arm(1, "q"), await o.arm(2, 3, 4), await o.caught(0), await o.caught(1, "z", 3),
      await o.looped(1, 2, 3), await o.lexical("L"), await closed(1),
      await defaults(1), await defaults(1, 5, { c: 0, d: 1, e: 2 }, 8, 9),
      await sloppy.call(1), await strict.call(1), await new Derived().m(1), await wide(round)];
    // Interleaved calls must not share their arguments.
    out.push(await Promise.all([1, 2, 3].map((i) => after(i, i * 10))));
    if (round < 1 || round > 38) console.log(out.join("\n"));
  }
  let thrown = "rejected";
  let promise;
  try { promise = throwing(); } catch { thrown = "threw"; }
  console.log(thrown, await promise.catch((e) => e));
}
main();
