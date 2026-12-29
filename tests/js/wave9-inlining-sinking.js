function assert(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

// ============================================================================
// 1. Post-Guard Unconditional Impure JS Body Inlining
// ============================================================================

// 1a. Property mutations + arithmetic inside inlined helper
function mutatePoint(p, dx, dy) {
  p.x = p.x + dx;
  p.y = p.y + dy;
  return p.x * 10 + p.y;
}

{
  const pt = { x: 1, y: 2 };
  let acc = 0;
  for (let i = 0; i < 200; i++) {
    acc += mutatePoint(pt, 1, 2);
  }
  assert(pt.x === 201 && pt.y === 402, "mutatePoint final: " + pt.x + "," + pt.y);
  assert(acc === 243600, "mutatePoint acc: " + acc);
}

// 1b. Helper constructing, mutating, and returning an object literal -> SROA across caller+callee
function buildRecord(id, base) {
  const rec = { id: id, score: base, valid: base >= 0 };
  rec.score = rec.score * 2 + (id & 3);
  return rec;
}

function makeTuple(a, b) {
  return [a + 1, b * 3];
}

{
  let total = 0;
  for (let i = 0; i < 300; i++) {
    const r = buildRecord(i, i + 5);
    const t = makeTuple(r.id, r.score);
    if (r.valid) {
      total += t[0] + t[1];
    }
  }
  assert(total === 324600, "cross-helper SROA total: " + total);
}

// 1c. 2-level nested impure helper chain (leafBump -> midTransform -> caller)
function leafBump(box, delta) {
  box.count = box.count + delta;
  return box.count;
}

function midTransform(box, delta) {
  const next = leafBump(box, delta);
  if ((next & 1) === 0) {
    box.evens = box.evens + 1;
  }
  return { next: next, evens: box.evens };
}

{
  const state = { count: 0, evens: 0 };
  let sum = 0;
  for (let i = 1; i <= 150; i++) {
    const step = midTransform(state, i);
    sum += step.next + step.evens;
  }
  assert(state.count === 11325 && state.evens === 74, "2-level state: " + JSON.stringify(state));
  assert(sum === 579387, "2-level sum: " + sum);
}

// 1d. Exception thrown mid-inlined-helper preserves pre-throw side effects (no speculative rollback!)
function mutateThenMaybeThrow(target, shouldThrow) {
  target.before = target.before + 1;
  if (shouldThrow) {
    throw "committed-boom:" + target.before;
  }
  target.after = target.after + 1;
  return target.after;
}

{
  const obj = { before: 0, after: 0 };
  let caught = "";
  for (let i = 0; i < 20; i++) {
    try {
      mutateThenMaybeThrow(obj, i === 15);
    } catch (e) {
      caught = String(e);
    }
  }
  assert(caught === "committed-boom:16", "mid-helper throw msg: " + caught);
  assert(obj.before === 20 && obj.after === 19, "mid-helper side effects: " + JSON.stringify(obj));
}

// 1e. Explicit Error().stack frame visibility & mid-loop callee rebinding guard fallback
function explicitErrorCallee(x) {
  if (x === 7) return new Error("stack-check").stack;
  return "ok";
}

{
  let st = "";
  for (let i = 0; i < 10; i++) {
    const v = explicitErrorCallee(i);
    if (i === 7) st = String(v);
  }
  assert(st.indexOf("explicitErrorCallee") !== -1, "Error.stack preserved: " + st);

  var rebindImpure = function (o) { o.n += 1; return o.n; };
  const bag = { n: 0 };
  let rsum = 0;
  for (let i = 0; i < 20; i++) {
    if (i === 10) rebindImpure = function (o) { o.n += 10; return o.n; };
    rsum += rebindImpure(bag);
  }
  assert(bag.n === 110 && rsum === 705, "rebindImpure: " + bag.n + "," + rsum);
}

// ============================================================================
// 2. Guarded Array.prototype.{forEach,map,filter,some,every,find} Loop Lowering
// ============================================================================

// 2a. Dense inline arrows, index-reading arrows, object-returning arrows, and variable callbacks
{
  const nums = [1, 2, 3, 4, 5, 6, 7, 8];
  let feSum = 0;
  nums.forEach(x => { feSum += x * x; });
  assert(feSum === 204, "forEach dense: " + feSum);

  const mappedIdx = nums.map((x, idx) => x * 10 + idx);
  assert(mappedIdx.join(",") === "10,21,32,43,54,65,76,87", "map with index: " + mappedIdx);

  const evens = nums.filter(x => (x & 1) === 0);
  assert(evens.join(",") === "2,4,6,8", "filter evens: " + evens);

  assert(nums.some(x => x === 6) === true, "some true");
  assert(nums.some(x => x > 100) === false, "some false");
  assert(nums.every(x => x >= 1) === true, "every true");
  assert(nums.every(x => x < 6) === false, "every false");
  assert(nums.find(x => x > 5) === 6, "find hit");
  assert(nums.find(x => x > 50) === undefined, "find miss");

  // Pipeline of filter -> map -> forEach with object literals & lexical `this`
  class PipelineRunner {
    constructor(scale) { this.scale = scale; }
    execute(items) {
      let total = 0;
      items
        .filter(it => it.active)
        .map(it => ({ label: it.name, val: it.v * this.scale }))
        .forEach(row => { total += row.val + row.label.length; });
      return total;
    }
  }
  const runner = new PipelineRunner(3);
  const rows = [
    { name: "aa", v: 4, active: true },
    { name: "bbb", v: 9, active: false },
    { name: "cccc", v: 7, active: true },
    { name: "d", v: 2, active: true },
  ];
  let pipeAcc = 0;
  for (let i = 0; i < 100; i++) pipeAcc += runner.execute(rows);
  assert(pipeAcc === 4600, "pipeline lexical this: " + pipeAcc);

  // Variable callback (hoisted PLAIN check + scalar table call)
  const varCb = function (x) { return x + 100; };
  assert([1, 2, 3].map(varCb).join(",") === "101,102,103", "variable callback map");
}

// 2b. Sparse hole semantics (`[1, , 3]`) across all 6 HOFs
{
  const holey = [10, , 30];
  const feSeen = [];
  holey.forEach((v, i) => feSeen.push(i + ":" + v));
  assert(feSeen.join(",") === "0:10,2:30", "holey forEach skips hole: " + feSeen);

  const holeyMapped = holey.map(v => v + 1);
  assert(holeyMapped.length === 3, "holey map length");
  assert(0 in holeyMapped && !(1 in holeyMapped) && 2 in holeyMapped, "holey map preserves hole");
  assert(holeyMapped[0] === 11 && holeyMapped[2] === 31, "holey map values");

  const holeyFiltered = [10, , 0, 25].filter(Boolean);
  assert(holeyFiltered.join(",") === "10,25", "holey filter skips hole");

  let someVisits = 0;
  assert(holey.some(v => { someVisits++; return v === undefined; }) === false, "holey some skips hole");
  assert(someVisits === 2, "holey some visit count: " + someVisits);

  let everyVisits = 0;
  assert(holey.every(v => { everyVisits++; return typeof v === "number"; }) === true, "holey every skips hole");
  assert(everyVisits === 2, "holey every visit count: " + everyVisits);

  // NOTE: Per ES2015+, `Array.prototype.find` DOES visit holes as `undefined`!
  const findSeen = [];
  const foundHole = holey.find((v, i) => { findSeen.push(i + ":" + String(v)); return v === undefined; });
  assert(foundHole === undefined && findSeen.join(",") === "0:10,1:undefined", "holey find visits hole: " + findSeen);
}

// 2c. Callback mutating / pushing / popping / shrinking receiver array mid-loop
{
  // Appending mid-map must NOT visit elements beyond initial length
  const grow = [1, 2, 3];
  const growMapped = grow.map((x, i, a) => {
    if (i === 0) a.push(99, 100);
    return x * 10;
  });
  assert(growMapped.join(",") === "10,20,30" && grow.length === 5, "mid-map push: " + growMapped);

  // Shrinking mid-forEach / mid-map must NOT visit popped trailing elements
  const shrink = [1, 2, 3, 4];
  const shrinkVisited = [];
  shrink.forEach((x, i, a) => {
    shrinkVisited.push(x);
    if (i === 1) a.pop();
  });
  assert(shrinkVisited.join(",") === "1,2,3", "mid-forEach pop: " + shrinkVisited);

  const shrinkMapArr = [10, 20, 30, 40];
  const shrinkMapped = shrinkMapArr.map((x, i, a) => {
    if (i === 0) a.length = 2;
    return x + 1;
  });
  assert(shrinkMapped.length === 4 && shrinkMapped[0] === 11 && shrinkMapped[1] === 21, "mid-map truncate values");
  assert(!(2 in shrinkMapped) && !(3 in shrinkMapped), "mid-map truncate holes");

  // find DOES visit indices past shrunk length (as `undefined`) up to initial length!
  const shrinkFind = [5, 6, 7];
  const findLog = [];
  shrinkFind.find((x, i, a) => {
    findLog.push(i + ":" + String(x));
    if (i === 0) a.length = 1;
    return false;
  });
  assert(findLog.join(",") === "0:5,1:undefined,2:undefined", "mid-find truncate visits undefined: " + findLog);

  // In-place update of upcoming element is observed
  const inplace = [1, 2, 3];
  const inplaceOut = inplace.map((x, i, a) => {
    if (i === 0) a[1] = 50;
    return x;
  });
  assert(inplaceOut.join(",") === "1,50,3", "mid-map inplace update: " + inplaceOut);
}

// 2d. `Array[Symbol.species]`, `Object.prototype[1]` indexed getter, and mid-loop exception
{
  // Custom species on subclass / custom constructor
  class MyArr extends Array {}
  const custom = new MyArr(1, 2, 3);
  const cm = custom.map(x => x * 2);
  const cf = custom.filter(x => x > 1);
  assert(cm instanceof MyArr && cm.join(",") === "2,4,6", "species map instanceof MyArr");
  assert(cf instanceof MyArr && cf.join(",") === "2,3", "species filter instanceof MyArr");

  // Prototype indexed getter consulted on hole
  Object.defineProperty(Object.prototype, 1, {
    configurable: true,
    get() { return 777; }
  });
  try {
    const protoHoley = [1, , 3];
    const pm = protoHoley.map(x => x + 1);
    assert(pm.join(",") === "2,778,4", "Object.prototype[1] getter on holey map: " + pm);
  } finally {
    delete Object.prototype[1];
  }

  // Callback throwing midway stops iteration cleanly
  let visitsBeforeThrow = 0;
  let caughtHof = "";
  try {
    [10, 20, 30, 40].map(x => {
      visitsBeforeThrow++;
      if (x === 30) throw "hof-stop";
      return x;
    });
  } catch (e) {
    caughtHof = String(e);
  }
  assert(caughtHof === "hof-stop" && visitsBeforeThrow === 3, "HOF mid-throw: " + visitsBeforeThrow);
}

// ============================================================================
// 3. Cold-Branch Allocation Sinking (`object_cse::sroa` v2)
// ============================================================================

// 3a. Mutated `$Object` sunk to cold return branch: preserves mutated fields, keys order, prototype & `===` identity
const coldBagLog = [];
function inspectEscapedObj(o) {
  coldBagLog.push({
    ref: o,
    sameSelf: o === o,
    protoOk: Object.getPrototypeOf(o) === Object.prototype,
    keys: Object.keys(o).join(","),
    snap: o.ok + "|" + o.data + "|" + o.tag,
  });
  return -o.data;
}

function runColdObjectEscape(i) {
  const res = { ok: i !== 42, data: i * 2, tag: "init" };
  res.data = res.data + 5;
  res.tag = "step";
  if (!res.ok) {
    return inspectEscapedObj(res);
  }
  return res.data;
}

{
  let sum = 0;
  for (let i = 0; i < 200; i++) {
    sum += runColdObjectEscape(i);
  }
  assert(sum === 40622, "cold object sink sum: " + sum);
  assert(coldBagLog.length === 1, "cold object escaped once");
  assert(coldBagLog[0].sameSelf && coldBagLog[0].protoOk, "cold object proto/identity");
  assert(coldBagLog[0].keys === "ok,data,tag", "cold object keys order: " + coldBagLog[0].keys);
  assert(coldBagLog[0].snap === "false|89|step", "cold object mutated values: " + coldBagLog[0].snap);
}

// 3b. Two cold escaping branches + fallthrough non-exiting cold branch
{
  const twoBranchLog = [];
  function handleErr(r) { twoBranchLog.push("err:" + r.code + ":" + r.val); return -1; }
  function handleRedirect(r) { twoBranchLog.push("redir:" + r.code + ":" + r.val); return -2; }

  function stepTwoCold(code, x) {
    const r = { code: code, val: x + 1 };
    r.val = r.val * 2;
    if (r.code < 0) return handleErr(r);
    if (r.code === 301) return handleRedirect(r);
    return r.val;
  }

  let acc = 0;
  for (let i = 0; i < 100; i++) {
    const code = i === 15 ? -5 : (i === 70 ? 301 : 200);
    acc += stepTwoCold(code, i);
  }
  assert(acc === 9923, "two cold branches acc: " + acc);
  assert(twoBranchLog.join("|") === "err:-5:32|redir:301:142", "two cold branches log: " + twoBranchLog);

  // Fallthrough cold capture (Case B: no uses after the `if`)
  let fallthroughCaptured = null;
  function stepFallthrough(i) {
    const out = i * 3;
    const debugRec = { idx: i, out: out };
    debugRec.out = debugRec.out + 1;
    if (i === 33) {
      fallthroughCaptured = debugRec;
    }
    return out;
  }
  let ftSum = 0;
  for (let i = 0; i < 60; i++) ftSum += stepFallthrough(i);
  assert(ftSum === 5310, "fallthrough sum: " + ftSum);
  assert(
    fallthroughCaptured !== null &&
    fallthroughCaptured.idx === 33 &&
    fallthroughCaptured.out === 100 &&
    Object.keys(fallthroughCaptured).join(",") === "idx,out",
    "fallthrough captured object: " + JSON.stringify(fallthroughCaptured)
  );
}

// 3c. Cold-branch sinking of dense `$Array`, `{ value, done }`, and cross-helper `ProducerInlined` return!
{
  let escapedArr = null;
  function stepColdArray(i) {
    const tup = [i, i + 1, i + 2];
    tup[1] = tup[1] * 10;
    if (i === 25) {
      escapedArr = tup;
      return -1;
    }
    return tup[0] + tup[1] + tup[2];
  }

  let arrSum = 0;
  for (let i = 0; i < 50; i++) arrSum += stepColdArray(i);
  assert(arrSum === 14987, "cold array sum: " + arrSum);
  assert(
    Array.isArray(escapedArr) &&
    escapedArr.length === 3 &&
    escapedArr.join(",") === "25,260,27",
    "cold array materialized: " + escapedArr
  );

  // Cross-helper `buildRecord` + cold-branch sinking in caller!
  let escapedCross = null;
  function callerWithCrossHelperSink(i) {
    const rec = buildRecord(i, i === 77 ? -3 : i);
    if (!rec.valid) {
      escapedCross = rec;
      return 0;
    }
    return rec.score;
  }

  let crossSum = 0;
  for (let i = 0; i < 100; i++) crossSum += callerWithCrossHelperSink(i);
  assert(crossSum === 9895, "cross-helper cold sink sum: " + crossSum);
  assert(
    escapedCross !== null &&
    escapedCross.id === 77 &&
    escapedCross.score === -5 &&
    escapedCross.valid === false &&
    Object.keys(escapedCross).join(",") === "id,score,valid",
    "cross-helper cold materialized: " + JSON.stringify(escapedCross)
  );

  // Iterator `{ value, done }` step record cold-branch sinking (hot path unpacks, cold path escapes exact step object)
  let escapedIterStep = null;
  const customIterable = {
    [Symbol.iterator]() {
      let cur = 0;
      return {
        next() {
          cur += 1;
          if (cur <= 50) return { value: cur * 3, done: false };
          return { value: 999, done: true };
        }
      };
    }
  };
  function consumeIterWithColdEscape() {
    const it = customIterable[Symbol.iterator]();
    let total = 0;
    while (true) {
      const step = it.next();
      if (step.done) {
        escapedIterStep = step;
        break;
      }
      total += step.value;
    }
    return total;
  }
  const iterTotal = consumeIterWithColdEscape();
  assert(iterTotal === 3825, "iterator cold sink total: " + iterTotal);
  assert(
    escapedIterStep !== null &&
    escapedIterStep.done === true &&
    escapedIterStep.value === 999 &&
    Object.getPrototypeOf(escapedIterStep) === Object.prototype,
    "iterator cold step materialized: " + JSON.stringify(escapedIterStep)
  );
}

console.log("wave9-inlining-sinking ok");
