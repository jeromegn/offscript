// Wave 8A regression: inline bump-pointer allocation coalescing (2..=6 chains
// and >6 chain splitting), moving-GC slow-path relocation across multi-object
// chains, gc_heap_data & card_table_biased dominator/loop hoisting, same-slot
// generational card-mark deduplication, and fresh constant-length array length
// and bounds-check elision.

function buildVNodeTree(seed) {
    // 6+ consecutive allocations in one straight-line trace:
    // inner props object + backing array, children array + backing array,
    // outer VNode object + backing array.
    const props = {
        id: seed,
        key: "k" + (seed & 15),
        active: (seed & 1) === 0,
    };
    const childA = { tag: "span", val: seed + 1 };
    const childB = { tag: "em", val: seed + 2 };
    const children = [childA, childB];
    return {
        type: "div",
        props,
        children,
        checksum: children.length + children[0].val + children[1].val,
    };
}

function buildChain8(x) {
    // >6 consecutive allocations in one function body to exercise chain splitting.
    const o0 = { v: x };
    const o1 = { v: x + 1, p: o0 };
    const o2 = { v: x + 2, p: o1 };
    const o3 = { v: x + 3, p: o2 };
    const o4 = { v: x + 4, p: o3 };
    const o5 = { v: x + 5, p: o4 };
    const o6 = { v: x + 6, p: o5 };
    const o7 = { v: x + 7, p: o6 };
    return o7.v + o7.p.p.p.p.p.p.p.v;
}

function stressMovingGcAndOldToYoungCards(iters) {
    // Retained old-space objects and arrays mutated repeatedly with young values.
    const oldHolder = { slotA: null, slotB: null, count: 0 };
    const oldArr = [null, null, null, null];
    const ring = new Array(128);
    let total = 0;

    for (let i = 0; i < iters; i++) {
        const tree = buildVNodeTree(i);
        ring[i & 127] = tree;

        // Repeated writes to the exact same slot on a promoted old-space object
        // without intervening calls (same-block & dominated-branch card dedup),
        // followed by allocation churn that forces nursery minor collections!
        const youngA = { n: i + 10 };
        const youngB = { n: i + 20 };
        const youngC = { n: i + 30 };
        oldHolder.slotA = youngA;
        oldHolder.slotA = youngB;
        if ((i & 1) === 0) {
            oldHolder.slotA = youngC;
        }
        oldHolder.slotB = tree;

        const idx = i & 3;
        oldArr[0] = youngA;
        oldArr[0] = youngB;
        oldArr[idx] = youngB;
        oldArr[idx] = youngC;

        total += tree.checksum + buildChain8(i & 63);
    }

    // Verify all retained ring entries and old->young references survived
    // moving nursery + major compactions completely intact.
    let ringSum = 0;
    for (let i = 0; i < 128; i++) {
        const node = ring[i];
        ringSum += node.props.id + node.children[0].val + node.children[1].val;
    }
    const holderVal = oldHolder.slotA.n + oldHolder.slotB.props.id;
    const arrVal = oldArr[0].n + oldArr[1].n + oldArr[2].n + oldArr[3].n;
    return [total, ringSum, holderVal, arrVal];
}

function testFreshConstantArraysAndClosures(rounds) {
    let acc = 0;
    for (let r = 0; r < rounds; r++) {
        const fixed = [r + 1, r + 2, r + 3, r + 4];
        const pair = [fixed[0] + fixed[3], fixed[1] + fixed[2]];
        const captured = r * 3;
        const fn = (d) => pair[0] + pair[1] + fixed.length + captured + d;
        for (let j = 0; j < fixed.length; j++) {
            acc += fn(fixed[j]);
        }
    }
    return acc;
}

async function testPromisesAndBoxes(n) {
    let sum = 0;
    for (let i = 0; i < n; i++) {
        const res = await Promise.resolve({ ok: true, v: i * 2 + 1, list: [i, i + 1] });
        sum += res.v + res.list[1] + String(i + 100).length;
    }
    return sum;
}

const [t1, t2, t3, t4] = stressMovingGcAndOldToYoungCards(12000);
const t5 = testFreshConstantArraysAndClosures(250);
testPromisesAndBoxes(200).then((t6) => {
    console.log([t1, t2, t3, t4, t5, t6].join(","));
});
