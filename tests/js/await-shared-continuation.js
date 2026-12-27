// One continuation serves every await of an activation, and is itself the
// reaction of the pending promise it waits for.
const log = [];
const say = (...parts) => log.push(parts.join(" "));
const defer = () => { let settle; const promise = new Promise((ok, no) => { settle = { ok, no }; }); return Object.assign(settle, { promise }); };

// Bisection over many sites, with an operand saved across each.
async function many(p) {
  let s = "";
  s = s + "a" + await p(0); s = s + "b" + await p(1); s = s + "c" + await p(2);
  s = s + "d" + await p(3); s = s + "e" + await p(4); s = s + "f" + await p(5);
  s = s + "g" + await p(6); s = s + "h" + await p(7); s = s + "i" + await p(8);
  s = s + "j" + await p(9); s = s + "k" + await p(10); s = s + "l" + await p(11);
  return s + (await p(12)) + (await p(13), "m") + [await p(14), await p(15)];
}
// Sites visited out of order and repeatedly.
async function weave(name, p) {
  let s = name;
  for (let i = 0; i < 6; i++) {
    try {
      if (i % 3 === 0) s += await p(i); else if (i % 3 === 1) await p(i); else { s += "<" + await p(i) + ">"; continue; }
      s += ".";
    } catch (error) { s += "!" + error + await p(9); }
    finally { if (i & 1) await p(9); s += "|"; }
  }
  return s;
}
const later = (i) => new Promise((ok) => Promise.resolve().then(() => Promise.resolve().then(() => ok(i))));
const mixed = (i) => i === 9 ? 9 : i % 2 ? Promise.reject(i) : i % 4 ? later(i) : i;

// Several activations and plain reactions share one promise, in order.
async function waits(name, a, b) {
  say(name, "a", await a);
  try { say(name, "b", await b); } catch (error) { say(name, "threw", error); }
  say(name, "again", await a);
}

// `constructor` runs user code before the await registers, and may throw.
function hostile(value, action) {
  const promise = Promise.resolve(value);
  Object.defineProperty(promise, "constructor", { get() { return action(); } });
  return promise;
}
async function reenter(depth) {
  const inner = [];
  const got = await hostile(depth, () => { if (depth) inner.push(reenter(depth - 1)); return Promise; });
  let caught;
  try { await hostile(0, () => { throw "ctor" + depth; }); } catch (error) { caught = error; }
  return [got, caught, await inner[0], await later(depth)].join();
}

class Sub extends Promise {}
const thenable = (value, times) => ({ then(ok, no) { for (let i = 0; i < times; i++) ok(value + i); no("late"); throw "ignored"; } });

class Base { name() { return "base" + this.id; } }
class Derived extends Base {
  id = 7;
  async both() { const a = super.name(); await later(); const b = super.name(); await 0; return a + b + super.name() + new.target; }
}
async function sloppy() {
  await later(1);
  const a = typeof this;
  await 0;
  undeclared_by_await = 1;
  await 0;
  return a + (function () { return typeof this; })() + arguments.length;
}
async function strict() { "use strict"; await later(1); try { undeclared_strict = 1; } catch (error) { await 0; return error.name + typeof (function () { return this; })(); } }

async function main() {
  say(await many((i) => i), await many(later), await many((i) => i % 3 ? i : later(i)));
  say(...await Promise.all(["x", "y"].map((name) => weave(name, mixed))));
  const a = defer(), b = defer();
  const all = [waits("1", a.promise, b.promise)];
  a.promise.then((v) => say("then", v));
  all.push(waits("2", a.promise, b.promise), waits("3", a.promise, b.promise));
  b.promise.catch((e) => say("catch", e));
  a.ok("A"); a.no("no"); say("sync"); await later(); b.no("B"); b.ok("no");
  await Promise.all(all);
  say(await reenter(3));
  say(await new Sub((ok) => ok(1)), await Sub.resolve(later(2)), await thenable(3, 2), await thenable(5, 1));
  try { await { get then() { throw "getter"; } }; } catch (error) { say(error); }
  say(await new Derived().both());
  say(await sloppy.call(1, 2, 3), await strict());
}
main().then(() => console.log(log.join("\n")), (error) => console.log("failed", error));
