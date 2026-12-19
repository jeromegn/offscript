// Vary the actual count, receiver and captured target at the same call site.
function eq(a, b) {
  if (!Object.is(a, b)) throw new Error("expected " + b + " but got " + a);
}
const slice = Array.prototype.slice;
function children(a, b, c) {
  "use strict";
  return arguments.length > 2 ? arguments.length > 3 ? slice.call(arguments, 2) : c : undefined;
}
function callChildren() { "use strict"; return children("div", null, "one", "two"); }
eq(children("p"), undefined);
eq(children("p", null, "a"), "a");
eq(callChildren().join("-"), "one-two");
eq(children("p", null, 1, 2, 3, 4, 5).join("-"), "1-2-3-4-5");
let prior;
let calls = 0;
Object.defineProperty(slice, "call", {
  configurable: true,
  get() {
    calls++;
    return function(args, from) {
      "use strict";
      eq(this, slice);
      eq(from, 2);
      eq(args.length, 4);
      eq(args[2], "one");
      eq(prior === args, false);
      prior = args;
      let threw = false;
      try { args.callee; } catch (e) { threw = e instanceof TypeError; }
      eq(threw, true);
      return args;
    };
  }
});
eq(callChildren(), prior);
eq(callChildren(), prior);
eq(calls, 2);
delete slice.call;
eq(callChildren().join("-"), "one-two");

function modify(a) {
  "use strict";
  if (a) {
    const args = arguments;
    args[1] = "changed";
    args.length = { valueOf() { return 2; } };
  }
  if (arguments.length > 1) return slice.call(arguments, 1);
  return [];
}
eq(modify(false, "old", 2).join("-"), "old-2");
eq(modify(true, "old", 2).join("-"), "changed");

function maker(prefix) {
  return function assemble(x) {
    "use strict";
    if (arguments.length > 1) return [prefix, this.value, slice.call(arguments, 1)];
    return arguments.length;
  };
}
const left = maker("L"), right = maker("R");
const obj = { value: 9, assemble: left };
function method() { return obj.assemble(0, "x", "y").join("/"); }
eq(method(), "L/9/x,y");
obj.assemble = right;
eq(method(), "R/9/x,y");
obj.assemble = () => ["replaced"];
eq(method(), "replaced");

// The same strict function can tail-transfer from its scalar entry to
// the general entry when a recursive call passes more than four values.
function expand(n) {
  "use strict";
  if (n === 0) return arguments.length > 1 ? slice.call(arguments, 1) : [];
  return expand(n - 1, 1, 2, 3, 4, 5);
}
eq(expand(20).join(""), "12345");
function sloppy() {
  if (arguments.length > 1) return arguments.callee;
  return undefined;
}
eq(sloppy(0, 1), sloppy);
function arity(expose) {
  "use strict";
  if (expose) {
    const obj = arguments;
    Object.defineProperty(obj, "length", { get() { return "2"; } });
  }
  return [arguments.length < 2, arguments.length >= 2, arguments.length === 2,
    arguments.length != 2, arguments.length >= 3 && "long"].join("/");
}
eq(arity(false, 1), "false/true/true/false/false");
eq(arity(true, 1, 2), "false/true/false/false/false");
eq(arity(false, 1, 2), "false/true/false/true/long");
print("ok");
