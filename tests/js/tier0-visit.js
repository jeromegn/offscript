// One factory, two capture cells, and one Parse Node per linked script.
(function () {
    "use strict";
    function factory(x) {
        function tag(parts) { return parts; }
        return function (v) { x += v; return [x, tag`visit`, this]; };
    }
    const a = factory(10), b = factory(20);
    const first = a(1);
    let last;
    for (let i = 0; i < 32; i++) {
        last = a(2);
        if (last[1] !== b(3)[1] || last[1] !== first[1] || last[2] !== undefined)
            throw Error("capture, receiver or template identity");
    }
    if (last[0] !== 75 || b(1)[0] !== 117) throw Error("independent captures");
    if (globalThis.previousVisitTemplate === first[1]) throw Error("namespace reused a template");
    globalThis.previousVisitTemplate = first[1];
    console.log("visit ok");
})();
