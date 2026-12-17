// Post-inlining shaped object literal fast paths & scalar replacement regressions:
// 1. Initializer evaluation order (including unread & throwing fields)
// 2. Local & parameter destructuring (`function f({ a, b }) { return a + b; }`)
// 3. Factory helpers (`makeOk` / `isOk`) and 2-level wrapper inlining
// 4. Nested literals (`{ a: { x: 1 }, b: 2 }`) and partial-escape nested literals
// 5. `typeof`, `Boolean`, `!`, `== null`, `=== null`, `=== undefined`, and dropped literals
// 6. `Object.prototype` getter & setter soundness
// 7. Multi-realm `%Object.prototype%` soundness & escaping fallback

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ": expected " + String(expected) + ", got " + String(actual));
  }
}

// 1. Initializer evaluation order
{
  const log = [];
  function rec(tag, v) {
    log.push(tag);
    return v;
  }
  function onlyMiddle() {
    const o = { a: rec("a", 1), b: rec("b", 2), c: rec("c", 3) };
    return o.b;
  }
  function reverseRead() {
    const o = { a: rec("x", 10), b: rec("y", 20), c: rec("z", 30) };
    return o.c - o.a;
  }
  function droppedLiteral() {
    ({ a: rec("d1", 5), b: rec("d2", 6) });
    return 99;
  }
  assertEq(onlyMiddle(), 2, "onlyMiddle");
  assertEq(reverseRead(), 20, "reverseRead");
  assertEq(droppedLiteral(), 99, "droppedLiteral");
  assertEq(log.join(","), "a,b,c,x,y,z,d1,d2", "evaluation order");

  let caught = "";
  try {
    const bad = {
      first: rec("beforeThrow", 1),
      second: (() => { throw new Error("boom"); })(),
      third: rec("afterThrow", 3),
    };
    print(bad.first);
  } catch (e) {
    caught = e.message;
  }
  assertEq(caught, "boom", "initializer throw");
  assertEq(log[log.length - 1], "beforeThrow", "stopped at throw");
  print("1:order ok");
}

// 2. Destructuring (local & across inlined function call boundary) + cold bailout
{
  function f({ a, b }) {
    return a + b;
  }
  function runDestructure(n) {
    let acc = 0;
    for (let i = 0; i < n; i++) {
      const { p, q } = { p: i + 1, q: i * 2 };
      acc += f({ a: p, b: q });
    }
    return acc;
  }
  assertEq(runDestructure(20), 590, "numeric destructuring");
  // Exercise polymorphic string fallback on `f({ a, b })` after numeric warmup:
  assertEq(f({ a: "hello-", b: "world" }), "hello-world", "string bailout destructuring");
  let nullErr = false;
  try {
    f(null);
  } catch (e) {
    nullErr = e instanceof TypeError;
  }
  assertEq(nullErr, true, "null destructuring TypeError");
  print("2:destructuring ok");
}

// 3. Factory helpers & 1-level / 2-level wrappers (Zod OK/isValid/handleResult pattern)
{
  const OK = (value) => ({ status: "valid", value });
  const isValid = (x) => x.status === "valid";
  const unwrapOrNeg = (ctx, res) => {
    if (isValid(res)) {
      return { ok: true, data: res.value + ctx.bias };
    }
    throw new Error("invalid");
  };
  function runFactory(n) {
    let sum = 0;
    for (let i = 0; i < n; i++) {
      const r = OK(i * 3);
      const out = unwrapOrNeg({ bias: 2 }, r);
      if (out.ok) sum += out.data;
    }
    return sum;
  }
  assertEq(runFactory(15), 345, "factory + wrapper scalar replacement");
  print("3:factory ok");
}

// 4. Nested literals & partial escape
{
  let escapedInner = null;
  function nestedFull(n) {
    let s = 0;
    for (let i = 0; i < n; i++) {
      const o = { a: { x: i + 1, y: i + 2 }, b: i + 3, wide: { k1: 1, k2: 2, k3: 3, k4: 4, k5: 5, k6: 6, k7: i } };
      s += o.a.x + o.a.y + o.b + o.wide.k7 + o.wide.k1;
    }
    return s;
  }
  function nestedPartialEscape(v) {
    const outer = { inner: { x: v, y: v + 1 }, tag: v * 10 };
    escapedInner = outer.inner;
    return outer.tag;
  }
  assertEq(nestedFull(10), 250, "nestedFull");
  assertEq(nestedPartialEscape(7), 70, "nestedPartialEscape tag");
  assertEq(escapedInner.x + escapedInner.y, 15, "escapedInner intact");
  assertEq(Object.getPrototypeOf(escapedInner) === Object.prototype, true, "escapedInner prototype");
  print("4:nested ok");
}

// 5. typeof, truthiness (`!!`, `!`), Boolean(), nullish predicates
{
  function checkPredicates(v) {
    const o = { val: v };
    const t1 = typeof o === "object";
    const t2 = typeof o;
    const b1 = !!o;
    const b2 = !o;
    const n1 = o === null;
    const n2 = null === o;
    const n3 = o !== undefined;
    const n4 = o == null;
    const n5 = o != null;
    return [t1, t2, b1, b2, n1, n2, n3, n4, n5, o.val].join(",");
  }
  assertEq(
    checkPredicates(42),
    "true,object,true,false,false,false,true,false,true,42",
    "predicates"
  );
  assertEq(Boolean({ val: 42 }), true, "Boolean builtin on literal");
  const origBoolean = globalThis.Boolean;
  let capturedVal = 0;
  globalThis.Boolean = function (obj) {
    capturedVal = obj.val;
    return false;
  };
  assertEq(Boolean({ val: 91 }), false, "overridden Boolean call");
  assertEq(capturedVal, 91, "overridden Boolean received materialized object");
  globalThis.Boolean = origBoolean;
  print("5:predicates ok");
}

// 6. Object.prototype getter & setter soundness
{
  let getterCalls = 0;
  let setterCalls = 0;
  let receiverWasValid = false;
  Object.defineProperty(Object.prototype, "__testScalarGetter", {
    get() {
      getterCalls++;
      receiverWasValid = (this instanceof Object) && this.own === 123;
      return 456;
    },
    configurable: true,
  });
  Object.defineProperty(Object.prototype, "__testScalarSetter", {
    get() {
      return 888;
    },
    set(_v) {
      setterCalls++;
    },
    configurable: true,
  });

  function readInherited() {
    const o = { own: 123 };
    return o.own + o.__testScalarGetter;
  }
  function defineOverSetter() {
    // Object literal uses [[DefineOwnProperty]], never invoking Object.prototype setter.
    const o = { __testScalarSetter: 777 };
    return o.__testScalarSetter;
  }

  assertEq(readInherited(), 579, "inherited getter value");
  assertEq(getterCalls, 1, "inherited getter called once");
  assertEq(receiverWasValid, true, "inherited getter receiver materialized");
  assertEq(defineOverSetter(), 777, "own data property shadows prototype accessor");
  assertEq(setterCalls, 0, "prototype setter never called on literal init");

  delete Object.prototype.__testScalarGetter;
  delete Object.prototype.__testScalarSetter;
  print("6:prototype ok");
}

// 7. Escaping per-site shaped literals & multi-realm prototype soundness
{
  function makeEscaping(i) {
    return { id: i, label: "item-" + i, active: (i & 1) === 0 };
  }
  const items = [];
  for (let i = 0; i < 8; i++) items.push(makeEscaping(i));
  assertEq(items.length, 8, "escaping count");
  assertEq(items[3].label, "item-3", "escaping field");
  assertEq(items[3].active, false, "escaping bool");
  assertEq(Object.getPrototypeOf(items[3]) === Object.prototype, true, "escaping prototype");
  assertEq(Object.keys(items[3]).join(","), "id,label,active", "escaping key order");

  if (typeof $262 === "object" && typeof $262.createRealm === "function") {
    const other = $262.createRealm().global;
    const foreignMake = other.eval("(function(x) { return { a: x, b: x + 1 }; })");
    const localObj = makeEscaping(1);
    const foreignObj = foreignMake(10);
    assertEq(Object.getPrototypeOf(localObj) === Object.prototype, true, "local realm proto");
    assertEq(Object.getPrototypeOf(foreignObj) === other.Object.prototype, true, "foreign realm proto");
    assertEq(Object.getPrototypeOf(foreignObj) !== Object.prototype, true, "distinct realm protos");
    assertEq(foreignObj.a + foreignObj.b, 21, "foreign realm values");
  }
  print("7:realms_and_escape ok");
}
