// Regression tests for Leap F2 arguments elision & variadic scalar specialization:
// - arguments.length & arguments[i] across for/while/do-while/switch/try-catch & 0..8 args
// - out-of-bounds, -0, NaN, fractional, string indices
// - Object.prototype[k] getter observing & mutating lazy arguments + callee (sloppy vs strict)
// - sloppy mapped arguments aliasing with formal parameters
// - ...rest across 0..8 args, sloppy this normalization, and stack-overflow recursion

function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || "mismatch") + ": got " + actual + ", expected " + expected);
  }
}

function assertThrows(fn, ErrorCtor, msg) {
  let threw = false;
  try {
    fn();
  } catch (e) {
    threw = true;
    if (!(e instanceof ErrorCtor)) {
      throw new Error((msg || "wrong error") + ": got " + e + ", expected " + ErrorCtor.name);
    }
  }
  if (!threw) {
    throw new Error((msg || "expected throw") + ": did not throw " + ErrorCtor.name);
  }
}

// 1. arguments.length only & arguments[i] in diverse control structures across 0..8 args
(function testArgumentsLoopsAndArities() {
  "use strict";
  function lenOnly() {
    return arguments.length;
  }
  function sumFor() {
    let s = 0;
    for (let i = 0; i < arguments.length; i++) s += arguments[i];
    return s;
  }
  function sumWhile() {
    let s = 0, i = 0;
    while (i < arguments.length) {
      s += arguments[i];
      i++;
    }
    return s;
  }
  function sumDoWhile() {
    if (arguments.length === 0) return 0;
    let s = 0, i = 0;
    do {
      s += arguments[i];
      i++;
    } while (i < arguments.length);
    return s;
  }
  function pickSwitch() {
    switch (arguments.length) {
      case 0: return -1;
      case 1: return arguments[0];
      case 2: return arguments[0] + arguments[1] * 10;
      default: return arguments[arguments.length - 1] + arguments[0];
    }
  }
  function sumTryCatch() {
    let s = 0, i = 0;
    try {
      while (i < arguments.length) {
        s += arguments[i];
        i++;
      }
    } catch (e) {
      return -999;
    }
    return s;
  }
  function nestedArgIndex() {
    return arguments[arguments[0]];
  }

  // Exercise 0..8 arguments directly (scalar 0..4, wide 5..6, vector 7..8)
  assertEq(lenOnly(), 0, "len 0");
  assertEq(lenOnly(1), 1, "len 1");
  assertEq(lenOnly(1, 2, 3, 4), 4, "len 4");
  assertEq(lenOnly(1, 2, 3, 4, 5), 5, "len 5");
  assertEq(lenOnly(1, 2, 3, 4, 5, 6), 6, "len 6");
  assertEq(lenOnly(1, 2, 3, 4, 5, 6, 7, 8), 8, "len 8");

  for (const fn of [sumFor, sumWhile, sumDoWhile, sumTryCatch]) {
    assertEq(fn(), 0, fn.name + " 0 args");
    assertEq(fn(5), 5, fn.name + " 1 arg");
    assertEq(fn(1, 2), 3, fn.name + " 2 args");
    assertEq(fn(1, 2, 3), 6, fn.name + " 3 args");
    assertEq(fn(1, 2, 3, 4), 10, fn.name + " 4 args");
    assertEq(fn(1, 2, 3, 4, 5), 15, fn.name + " 5 args");
    assertEq(fn(1, 2, 3, 4, 5, 6), 21, fn.name + " 6 args");
    assertEq(fn(1, 2, 3, 4, 5, 6, 7), 28, fn.name + " 7 args");
    assertEq(fn(1, 2, 3, 4, 5, 6, 7, 8), 36, fn.name + " 8 args");
    assertEq(fn.apply(null, [2, 4, 6]), 12, fn.name + " apply 3");
    assertEq(fn.apply(null, [1, 2, 3, 4, 5, 6]), 21, fn.name + " apply 6");
  }

  assertEq(pickSwitch(), -1, "switch 0");
  assertEq(pickSwitch(7), 7, "switch 1");
  assertEq(pickSwitch(3, 4), 43, "switch 2");
  assertEq(pickSwitch(2, 9, 8), 10, "switch 3");
  assertEq(pickSwitch(2, 9, 8, 7, 6, 5), 7, "switch 6");
  assertEq(nestedArgIndex(2, 10, 20, 30), 20, "nested arguments[arguments[0]]");

  // Non-number elements (strings, undefined, booleans) in split & non-split paths
  function concatWhile() {
    let out = "", i = 0;
    while (i < arguments.length) {
      out += String(arguments[i]) + ",";
      i++;
    }
    return out;
  }
  assertEq(concatWhile(1, undefined, "hi", true), "1,undefined,hi,true,", "mixed types while");
})();

// 2. Edge-case indices: -0, negative, fractional, NaN, Infinity, string key, out-of-bounds
(function testEdgeIndices() {
  "use strict";
  function readAt(idx) {
    // Use while so elide_arguments_object handles it
    let res;
    let done = false;
    while (!done) {
      res = arguments[idx];
      done = true;
    }
    return res;
  }
  assertEq(readAt(-0, 10, 20), -0, "-0 maps to index 0");
  assertEq(readAt(1, 10, 20), 10, "index 1");
  assertEq(readAt(-1, 10, 20), undefined, "negative index");
  assertEq(readAt(1.5, 10, 20), undefined, "fractional index");
  assertEq(readAt(NaN, 10, 20), undefined, "NaN index");
  assertEq(readAt(Infinity, 10, 20), undefined, "Infinity index");
  assertEq(readAt(99, 10, 20), undefined, "OOB index");
  assertEq(readAt("1", 10, 20), 10, "string '1' index");
})();

// 3. Object.prototype[5] getter: lazy materialization, mutations, and callee (sloppy vs strict)
(function testPrototypeGetterOnArguments() {
  let seenTag = "";
  let seenLen = -1;
  let seenCallee = null;
  let calleeThrew = false;

  Object.defineProperty(Object.prototype, 5, {
    configurable: true,
    get() {
      seenTag = Object.prototype.toString.call(this);
      seenLen = this.length;
      try {
        seenCallee = this.callee;
      } catch (e) {
        if (e instanceof TypeError) calleeThrew = true;
      }
      // Mutate the lazily materialized ArgumentsObject!
      this.length = 99;
      this[0] = 777;
      return 555;
    },
  });

  try {
    // Strict function: callee getter MUST throw TypeError; subsequent reads observe mutations!
    function strictProbe() {
      "use strict";
      let beforeLen = arguments.length;
      let oob = 0;
      let i = 0;
      while (i < 1) {
        oob = arguments[5];
        i++;
      }
      return [beforeLen, oob, arguments.length, arguments[0]];
    }
    const rStrict = strictProbe(11, 22);
    assertEq(seenTag, "[object Arguments]", "strict proto getter sees ArgumentsObject");
    assertEq(seenLen, 2, "strict proto getter sees original length");
    assertEq(calleeThrew, true, "strict arguments.callee threw TypeError");
    assertEq(rStrict.join(","), "2,555,99,777", "strict subsequent reads observe getter mutations");

    // Sloppy 0-param function: callee MUST equal sloppyProbe!
    seenTag = "";
    seenLen = -1;
    seenCallee = null;
    calleeThrew = false;
    function sloppyProbe() {
      let beforeLen = arguments.length;
      let oob = 0;
      let i = 0;
      while (i < 1) {
        oob = arguments[5];
        i++;
      }
      return [beforeLen, oob, arguments.length, arguments[0]];
    }
    const rSloppy = sloppyProbe(33, 44, 55);
    assertEq(seenTag, "[object Arguments]", "sloppy proto getter sees ArgumentsObject");
    assertEq(seenLen, 3, "sloppy proto getter sees original length");
    assertEq(calleeThrew, false, "sloppy arguments.callee did not throw");
    assertEq(seenCallee, sloppyProbe, "sloppy arguments.callee === sloppyProbe");
    assertEq(rSloppy.join(","), "3,555,99,777", "sloppy subsequent reads observe getter mutations");
  } finally {
    delete Object.prototype[5];
  }
})();

// 4. Sloppy mapped arguments aliasing MUST NOT be broken!
(function testSloppyMappedArguments() {
  function mappedFormalToArg(a, b) {
    a = 100;
    let s = 0, i = 0;
    while (i < arguments.length) {
      s += arguments[i];
      i++;
    }
    return s;
  }
  assertEq(mappedFormalToArg(1, 2, 3), 105, "mapped formal write visible in arguments[0]");

  function mappedArgToFormal(a, b) {
    let i = 0;
    while (i < 1) {
      arguments[1] = 200;
      i++;
    }
    return a + b;
  }
  assertEq(mappedArgToFormal(5, 6), 205, "mapped arguments[1] write visible in formal b");
})();

// 5. ...rest parameters across 0..8 args, sloppy this, and recursion stack overflow
(function testRestParameters() {
  "use strict";
  function r0(...rest) { return rest; }
  function r1(a, ...rest) { return [a, rest]; }
  function r2(a, b, ...rest) { return [a, b, rest]; }
  function r3(a, b, c, ...rest) { return [a, b, c, rest]; }
  function r4(a, b, c, d, ...rest) { return [a, b, c, d, rest]; }
  function r5(a, b, c, d, e, ...rest) { return [a, b, c, d, e, rest]; }

  assertEq(Array.isArray(r0()), true, "r0 is Array");
  assertEq(r0().length, 0, "r0() empty");
  assertEq(r0(1, 2, 3, 4).join(","), "1,2,3,4", "r0 4 args");
  assertEq(r0(1, 2, 3, 4, 5, 6).join(","), "1,2,3,4,5,6", "r0 6 args");
  assertEq(r0(1, 2, 3, 4, 5, 6, 7, 8).join(","), "1,2,3,4,5,6,7,8", "r0 8 args");

  // Explicit undefined is a present element (not a hole!)
  const withUndef = r0(undefined, 2);
  assertEq(withUndef.length, 2, "rest undefined length");
  assertEq(0 in withUndef, true, "rest undefined is not a hole");
  assertEq(withUndef[0], undefined, "rest[0] is undefined");

  assertEq(r1().join("|"), "|", "r1 0 args");
  assertEq(r1(10)[1].length, 0, "r1 1 arg rest empty");
  assertEq(r1(10, 20, 30)[1].join(","), "20,30", "r1 3 args");
  assertEq(r1(10, 20, 30, 40)[1].join(","), "20,30,40", "r1 4 args");
  assertEq(r1(10, 20, 30, 40, 50, 60)[1].join(","), "20,30,40,50,60", "r1 6 args");
  assertEq(r1(10, 20, 30, 40, 50, 60, 70, 80)[1].join(","), "20,30,40,50,60,70,80", "r1 8 args");

  assertEq(r2(1, 2, 3, 4)[2].join(","), "3,4", "r2 4 args");
  assertEq(r2(1, 2, 3, 4, 5, 6)[2].join(","), "3,4,5,6", "r2 6 args");

  assertEq(r3(1, 2, 3)[3].length, 0, "r3 3 args empty");
  assertEq(r3(1, 2, 3, 4)[3].join(","), "4", "r3 4 args");
  assertEq(r3(1, 2, 3, 4, 5, 6)[3].join(","), "4,5,6", "r3 6 args");

  assertEq(r4(1, 2, 3, 4)[4].length, 0, "r4 4 args empty");
  assertEq(r4(1, 2, 3, 4, 5)[4].join(","), "5", "r4 5 args");
  assertEq(r4(1, 2, 3, 4, 5, 6, 7)[4].join(","), "5,6,7", "r4 7 args");

  assertEq(r5(1, 2, 3, 4)[4], undefined, "r5 4 args missing e");
  assertEq(r5(1, 2, 3, 4)[5].length, 0, "r5 4 args empty rest");
  assertEq(r5(1, 2, 3, 4, 5, 6, 7)[5].join(","), "6,7", "r5 7 args");
})();

// 6. Sloppy this & stack-overflow recursion in BOTH scalar (2 args) AND vector (6 args) paths
(function testRestSloppyThisAndOverflow() {
  function sloppyRestThis(a, ...rest) {
    return [this === globalThis, rest.length];
  }
  assertEq(sloppyRestThis(1, 2).join(","), "true,1", "sloppy rest 2-arg bare this");
  assertEq(sloppyRestThis(1, 2, 3, 4, 5, 6).join(","), "true,5", "sloppy rest 6-arg bare this");

  function recurse2(a, ...rest) {
    return recurse2(a + 1, rest.length);
  }
  assertThrows(() => recurse2(0, 1), RangeError, "rest 2-arg recursion throws RangeError");

  function recurse6(a, ...rest) {
    return recurse6(a + 1, 1, 2, 3, 4, rest.length);
  }
  assertThrows(() => recurse6(0, 1, 2, 3, 4, 5), RangeError, "rest 6-arg recursion throws RangeError");
})();

console.log("leap-f2-arguments-rest ok");
