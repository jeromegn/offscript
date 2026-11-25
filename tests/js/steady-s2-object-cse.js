function assert(condition) {
    if (!condition) throw new Error("receiver read changed");
}

function read(o) {
    const a = o.a;
    const b = o.b;
    const c = o.c;
    const d = o.d;
    return [a, b, c, d];
}

const warm = { a: "a", b: "b", c: "c", d: "d" };
for (let i = 0; i < 30; i++) {
    const row = read(warm);
    assert(row[0] === "a" && row[1] === "b" && row[2] === "c" && row[3] === "d");
}

let getters = 0;
const changed = { a: "a", b: "b", c: "c", d: "d" };
Object.defineProperty(changed, "b", {
    get() {
        getters++;
        delete this.c;
        this.d = "changed";
        for (let i = 0; i < 24; i++) this["extra" + i] = i;
        return "getter";
    }
});
const row = read(changed);
assert(row[0] === "a" && row[1] === "getter" && row[2] === undefined && row[3] === "changed");
assert(getters === 1);

const parent = { b: "inherited" };
const child = Object.create(parent);
child.a = "a";
child.c = "c";
child.d = "d";
assert(read(child)[1] === "inherited");
Object.defineProperty(parent, "b", {
    get() {
        delete this.d;
        return "inherited getter";
    }
});
const inherited = read(child);
assert(inherited[1] === "inherited getter" && inherited[3] === undefined);

function reassign(o, next) {
    const a = o.a;
    o = next;
    const b = o.b;
    const c = o.c;
    return [a, b, c];
}
const reassigned = reassign(warm, { a: "other", b: "next b", c: "next c" });
assert(reassigned[0] === "a" && reassigned[1] === "next b" && reassigned[2] === "next c");

// The read of a is already a hit on this exact receiver when b mutates it.
// c had its own warmed slot and must be resolved against the new layout.
let mutate = false;
const prototype = {
    get b() {
        if (mutate) {
            delete this.c;
            this.d = "new d";
        }
        return "b";
    }
};
const reused = Object.create(prototype);
reused.a = "a";
reused.c = "c";
reused.d = "d";
function readWithInheritedGetter(o) {
    const a = o.a;
    const b = o.b;
    const c = o.c;
    const d = o.d;
    return [a, b, c, d];
}
for (let i = 0; i < 30; i++) assert(readWithInheritedGetter(reused)[2] === "c");
mutate = true;
const invalidated = readWithInheritedGetter(reused);
assert(invalidated[0] === "a" && invalidated[1] === "b" &&
       invalidated[2] === undefined && invalidated[3] === "new d");

function loopReads(o, count) {
    let sum = 0;
    for (let i = 0; i < count; i++) {
        const a = o.a;
        const b = o.b;
        const c = o.c;
        const d = o.d;
        sum += (a | 0) + (b | 0) + (c | 0) + (d | 0);
    }
    return sum;
}
assert(loopReads({ a: 1, b: 2, c: 3, d: 4 }, 30) === 300);
const loopReceiver = { a: 1, get b() { return ++this.c; }, c: 10, d: 4 };
assert(loopReads(loopReceiver, 3) === 87);
