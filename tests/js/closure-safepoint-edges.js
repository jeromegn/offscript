// Keep references live across sibling calls, loop backedges and both exits
// of a call that collects. Capturing the local and updating it are optional.
function check(condition) {
  if (!condition) throw new Error("lost reference across a collection");
}

function crossEdge(value, fail) {
  const wrapper = { value };
  if (typeof JAWSM === "object") JAWSM.collectGarbage();
  if (fail) throw wrapper;
  return wrapper;
}

function hold(initial, captureAt) {
  let current = initial;
  let read, replace;
  for (let i = 0; i < 5; i++) {
    if (i === captureAt) {
      read = () => current;
      replace = next => { current = next; };
    }
    const prior = current;
    const next = { prior, label: "step-" + i };
    const left = crossEdge(next, false);
    let right;
    try {
      right = crossEdge(prior, (i & 1) !== 0);
    } catch (e) {
      right = e;
    }
    check(left.value === next && right.value === prior);
    check(next.prior === current && next.label === "step-" + i);
    if (replace && i % 2 === 0) replace(next);
    else current = next;
    check(current === next && (!read || read() === current));
  }
  return read || current;
}

const root = { label: "root" };
for (const captureAt of [-1, 0, 2, 4]) {
  const result = hold(root, captureAt);
  if (typeof JAWSM === "object") JAWSM.collectGarbage();
  let value = captureAt === -1 ? result : result();
  for (let i = 4; i >= 0; i--) {
    check(value.label === "step-" + i);
    value = value.prior;
  }
  check(value === root);
}
