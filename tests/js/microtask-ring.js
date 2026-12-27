// A chain of individual jobs crosses into the ring as soon as jobs overlap.
// Exercise growth with the first job still waiting, growth across the end
// of the ring during dispatch, and the transition back to individual jobs.
const seen = [];
const expected = [];
function enqueue(i) {
    expected.push(i);
    function check(value) {
        if (value !== i) throw new Error('wrong argument ' + value + ' at ' + i);
        seen.push(value);
        if (i === 130) {
            for (let j = 220; j < 750; j++) enqueue(j);
        }
        if (i === 749) chain(750);
    }
    switch (i % 3) {
        case 0: queueMicrotask(() => check(i)); break;
        case 1: Promise.resolve(i).then(check); break;
        case 2: Promise.reject(i).catch(check); break;
    }
}
function chain(i) {
    expected.push(i);
    queueMicrotask(() => {
        seen.push(i);
        if (i === 761) {
            if (seen.length !== 762 || seen.join() !== expected.join()) throw new Error('microtask order');
            console.log('jobs', seen.length);
        } else if (i === 4) {
            for (let j = 5; j < 220; j++) enqueue(j);
        } else {
            chain(i + 1);
        }
    });
}
chain(0);
