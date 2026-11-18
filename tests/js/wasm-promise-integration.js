// The sections encode two small original modules. add(x) returns x+1.
// run(x) calls the imported step twice, then adds one.
const plain = new WebAssembly.Module(Uint8Array.of(0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,3,2,1,0,7,7,1,3,97,100,100,0,0,10,9,1,7,0,32,0,65,1,106,11));
const waiting = new WebAssembly.Module(Uint8Array.of(0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,2,12,1,3,101,110,118,4,115,116,101,112,0,0,3,2,1,0,7,7,1,3,114,117,110,0,1,10,13,1,11,0,32,0,16,0,16,0,65,1,106,11));

const say = (...values) => print(values.map(String).join(" "));
const { promising, Suspending, SuspendError } = WebAssembly;
function printDescriptor(name) {
    const { writable, enumerable, configurable } = Object.getOwnPropertyDescriptor(WebAssembly, name);
    const fn = WebAssembly[name];
    say(name, fn.name, fn.length, writable, enumerable, configurable, String(fn));
}
printDescriptor("Suspending");
printDescriptor("promising");
printDescriptor("SuspendError");
say(SuspendError("x") instanceof Error, new SuspendError("x").toString());
const ctor = new Suspending(() => 0);
say(Object.prototype.toString.call(ctor), Object.getPrototypeOf(ctor) === Suspending.prototype);

const { add } = new WebAssembly.Instance(plain).exports;
Object.defineProperty(add, "name", { value: "changed" });
Object.defineProperty(add, "length", { value: 8 });
const fast = promising(add);
say(fast.name, fast.length, String(fast).includes("[native code]"), Object.hasOwn(fast, "prototype"));
say(promising(fast).length);
for (const bad of [() => Suspending(() => 0), () => new Suspending(add), () => new Suspending(fast),
                   () => promising(() => 0), () => new fast(0)]) {
    try { bad(); say("missing error"); } catch (error) { say(error.name); }
}

let settles = [];
const { run } = new WebAssembly.Instance(waiting, {
    env: { step: new Suspending(x => new Promise(resolve => { settles.push(resolve); say("step", x); })) }
}).exports;

const unwrapped = new WebAssembly.Instance(waiting, {
    env: { step: new Suspending(() => Promise.resolve(1)) }
}).exports.run;
try { unwrapped(0); say("missing error"); } catch (error) { say(error instanceof SuspendError); }
const wrapped = promising(run);
const marker = {};
const rejects = promising(new WebAssembly.Instance(waiting, {
    env: { step: new Suspending(() => Promise.reject(marker)) }
}).exports.run);

(async () => {
    say("fast", await fast(4));
    const output = wrapped(10);
    say("waiting", settles.length);
    settles.shift()(20);
    await Promise.resolve();
    say("waiting", settles.length);
    settles.shift()(30);
    say("resumed", await output);
    try { await rejects(0); } catch (error) { say("rejected", error === marker); }

    const order = [];
    const sync = promising(new WebAssembly.Instance(waiting, {
        env: { step: new Suspending(value => { order.push(value); return value + 1; }) }
    }).exports.run);
    const pending = sync(5);
    order.push("after");
    say("plain return", await pending, order.join(","));

    let stop;
    const blocked = new Promise(resolve => { stop = resolve; });
    const limit = promising(new WebAssembly.Instance(waiting, {
        env: { step: new Suspending(() => blocked) }
    }).exports.run);
    const many = [];
    for (let i = 0; i < 32; i++) many.push(limit(i));
    // The Store bound is exercised in a Rust fixture; Node has a different limit.
    stop(7);
    say("parallel", (await Promise.all(many)).length, await limit(0));
})();
