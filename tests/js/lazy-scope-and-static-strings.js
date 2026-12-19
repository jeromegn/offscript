function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ": expected " + JSON.stringify(expected) + ", got " + JSON.stringify(actual));
  }
}

// 1. Recursive renderer mimicking Preact _renderToString:
//    captures params & locals only in cold branches and catch clauses.
function renderNode(vnode, ctx, isSvg, selectVal, parent, isAsync, opts, hooks) {
  if (vnode == null || vnode === true || vnode === false || vnode === "") return "";
  if (typeof vnode !== "object") return String(vnode);
  if (Array.isArray(vnode)) {
    var out = "";
    for (var i = 0; i < vnode.length; i++) {
      out += renderNode(vnode[i], ctx, isSvg, selectVal, vnode, isAsync, opts, hooks);
    }
    return out;
  }
  var type = vnode.type;
  var props = vnode.props || {};
  if (typeof type === "function") {
    var rendered;
    var boundary = props.boundary && function (err) {
      var fallback = function () {
        return renderNode(props.fallback, ctx, isSvg, selectVal, vnode, isAsync, opts, hooks);
      };
      return "[boundary:" + err.message + ":" + fallback() + "]";
    };
    try {
      rendered = type(props, ctx);
      return renderNode(rendered, ctx, isSvg, selectVal, vnode, isAsync, opts, hooks);
    } catch (t) {
      if (boundary) return boundary(t);
      if (!isAsync && opts && opts.onError) {
        var recovered = function retry(err) {
          return opts.onError(err, vnode, function (nextNode, nextParent) {
            try {
              return renderNode(nextNode, ctx, isSvg, selectVal, nextParent, isAsync, opts, hooks);
            } catch (e) {
              return retry(e);
            }
          });
        }(t);
        if (recovered !== undefined) return recovered;
      }
      if (isAsync && t && typeof t.resume === "function") {
        return t.resume(function resume() {
          return renderNode(props.fallback, ctx, isSvg, selectVal, vnode, false, opts, hooks);
        });
      }
      throw t;
    }
  }
  if (type === "select") {
    selectVal = props.value;
  }
  var attrs = props.className ? ' class="' + props.className + '"' : "";
  var body = renderNode(props.children, ctx, isSvg || type === "svg", selectVal, vnode, isAsync, opts, hooks);
  if (type === "option" && selectVal === props.value) {
    attrs += " selected";
  }
  return "<" + type + attrs + ">" + body + "</" + type + ">";
}

function Card(props) {
  return {
    type: "article",
    props: {
      className: props.featured ? "card featured" : "card",
      children: [
        { type: "h3", props: { children: props.title } },
        { type: "span", props: { className: "sku", children: props.sku } },
      ],
    },
  };
}

function FailingComponent(props) {
  throw new Error(props.msg || "boom");
}

// Hot synchronous path (no closures created anywhere in recursive tree).
var tree = {
  type: "div",
  props: {
    className: "layout",
    children: [
      { type: Card, props: { featured: true, title: "Plan A", sku: "SKU-1" } },
      { type: Card, props: { featured: false, title: "Plan B", sku: "SKU-2" } },
      {
        type: "select",
        props: {
          value: "b",
          children: [
            { type: "option", props: { value: "a", children: "A" } },
            { type: "option", props: { value: "b", children: "B" } },
          ],
        },
      },
    ],
  },
};
assertEq(
  renderNode(tree, { theme: "dark" }, false, undefined, null, false, null, {}),
  '<div class="layout"><article class="card featured"><h3>Plan A</h3><span class="sku">SKU-1</span></article><article class="card"><h3>Plan B</h3><span class="sku">SKU-2</span></article><select><option>A</option><option selected>B</option></select></div>',
  "hot sync render"
);

// Cold boundary closure path (try throws, boundary closure captures params & props).
assertEq(
  renderNode(
    { type: FailingComponent, props: { boundary: true, msg: "oops", fallback: { type: "p", props: { children: "safe" } } } },
    {}, false, undefined, null, false, null, {}
  ),
  "[boundary:oops:<p>safe</p>]",
  "cold boundary catch"
);

// Cold catch named-function-expression onError recovery path.
var attempts = 0;
assertEq(
  renderNode(
    { type: FailingComponent, props: { msg: "err1" } },
    {}, false, undefined, null, false,
    {
      onError: function (err, node, retry) {
        attempts++;
        if (attempts === 1) {
          return retry({ type: FailingComponent, props: { msg: "err2" } }, node);
        }
        return "recovered:" + err.message;
      },
    },
    {}
  ),
  "recovered:err2",
  "cold onError retry"
);

// Cold async/suspense resume closure path.
assertEq(
  renderNode(
    {
      type: function () { throw { resume: function (fn) { return "resumed:" + fn(); } }; },
      props: { fallback: { type: "em", props: { children: "ok" } } },
    },
    {}, false, undefined, null, true, null, {}
  ),
  "resumed:<em>ok</em>",
  "cold resume closure"
);

// 2. Post-escape outer writes must stay visible to earlier closures.
function postEscapeWrite(a, makeClosure) {
  var fn = null;
  if (makeClosure) {
    fn = function () { return a; };
  }
  a = a + 10;
  return fn ? fn() + ":" + a : "hot:" + a;
}
assertEq(postEscapeWrite(5, false), "hot:15", "postEscapeWrite hot");
assertEq(postEscapeWrite(5, true), "15:15", "postEscapeWrite cold");

// 3. Closure mutating captured var must be visible to outer reads and other closures.
function childMutates(x, mode) {
  var inc = null;
  var read = null;
  if (mode > 0) {
    inc = function (d) { x += d; return x; };
  }
  if (mode > 1) {
    read = function () { return x; };
  }
  if (inc) {
    inc(3);
    x += 1;
    inc(2);
  }
  return read ? [x, read()].join("/") : String(x);
}
assertEq(childMutates(10, 0), "10", "childMutates hot");
assertEq(childMutates(10, 1), "16", "childMutates one closure");
assertEq(childMutates(10, 2), "16/16", "childMutates shared scope");

// 4. Assignment RHS itself triggers lazy scope materialization.
function rhsEscape(cond) {
  var x = 1;
  var getter = null;
  if (cond) {
    x = (getter = function () { return x; }, 42);
  }
  return getter ? getter() + ":" + x : "hot:" + x;
}
assertEq(rhsEscape(false), "hot:1", "rhsEscape hot");
assertEq(rhsEscape(true), "42:42", "rhsEscape cold");

// 5. Loop with conditional closure capture (var semantics).
function loopColdCapture(limit, captureAt) {
  var fns = [];
  for (var i = 0; i < limit; i++) {
    if (i === captureAt) {
      fns.push(function () { return i; });
    }
  }
  return fns.length ? fns[0]() : i;
}
assertEq(loopColdCapture(5, -1), 5, "loopColdCapture hot");
assertEq(loopColdCapture(5, 2), 5, "loopColdCapture cold");

// 6. Try/catch throwing after materialization in try, with second closure in catch.
function tryMaterializeThenCatch(x, shouldThrow) {
  var a = x;
  var f1 = null;
  var f2 = null;
  try {
    if (shouldThrow) {
      f1 = function () { a += 5; return a; };
      f1();
      throw new Error("after-materialize");
    }
  } catch (e) {
    f2 = function () { return a + ":" + e.message; };
  }
  return f2 ? f2() + ":" + a : "hot:" + a;
}
assertEq(tryMaterializeThenCatch(7, false), "hot:7", "tryMaterialize hot");
assertEq(tryMaterializeThenCatch(7, true), "12:after-materialize:12", "tryMaterialize cold");

// Mapped arguments and a closure must observe the same parameter binding.
function mappedCapture(value, capture) {
  if (!capture) return value;
  var getter = function () { return value; };
  arguments[0] += 2;
  return getter();
}
assertEq(mappedCapture(3, false), 3, "mappedCapture hot");
assertEq(mappedCapture(3, true), 5, "mappedCapture shared binding");

// Hoisted StaticString literal identity, equality, and cold error messages.
function makeTags(flag) {
  return [
    "article",
    flag ? "card featured" : "card",
    "header",
    "Backordered",
    " available",
    "/mo",
  ];
}
var t1 = makeTags(true);
var t2 = makeTags(true);
var t3 = makeTags(false);
for (var k = 0; k < t1.length; k++) {
  assertEq(t1[k] === t2[k], true, "literal strict eq " + k);
  assertEq(t1[k] == t2[k], true, "literal loose eq " + k);
  assertEq(typeof t1[k], "string", "literal typeof " + k);
}
assertEq(t1[1], "card featured", "featured class");
assertEq(t3[1], "card", "plain class");
assertEq(t1[0].length, 7, "article len");
assertEq(t1[3].charCodeAt(0), 66, "Backordered charCodeAt");

var caughtMsg = "";
try {
  throw new Error("cold-error-message-literal");
} catch (err) {
  caughtMsg = err.message;
}
assertEq(caughtMsg, "cold-error-message-literal", "cold error literal");

console.log("lazy-scope-and-static-strings ok");
