// The host varies namespace order and heat while linking the same page text.
var replayPhase = typeof replayVisit === "undefined" ? 0 : replayVisit;
globalThis.replayGlobal = 41 + replayPhase;
var replayDefault = {title: "card", completed: false, priority: 7};
if (replayPhase & 1) replayDefault = {priority: 7, completed: false, title: "card"};
if (replayPhase & 2) {
    replayDefault = Object.create(replayDefault);
    replayDefault.priority = 7;
}
if (replayPhase & 4) globalThis.replayMissing = 23;
var replayBody = "with (obj || {}) { return [completed, title, priority, replayGlobal, typeof replayMissing, token].join('|'); }";
function replayTemplate() { return new Function("obj", "token", replayBody); }
function replayOther() { return new Function("obj", "token", "with (obj || {}) { return token + ':' + priority; }"); }
var replayMain, replayAux;
// A whole Wasm program has no dynamic compiler. Exercise the same object
// environments there with source functions. Every model-host visit uses Function.
if (typeof replayVisit === "undefined" && typeof globalThis.eval !== "function") {
    replayMain = function (obj, token) {
        with (obj || {}) { return [completed, title, priority, replayGlobal, typeof replayMissing, token].join('|'); }
    };
    replayAux = function (obj, token) { with (obj || {}) { return token + ':' + priority; } };
} else if (replayPhase & 1) { replayAux = replayOther(); replayMain = replayTemplate(); }
else { replayMain = replayTemplate(); replayAux = replayOther(); }
function replayCopy(obj, source) {
    for (var key in source) if (obj[key] === void 0) obj[key] = source[key];
    return obj;
}
function replayModel(i) {
    var obj = i & 1 ? {id: i} : {sequence: i, id: i};
    if (i & 2) obj.title = "given";
    if ((i & 15) === 7) {
        // Deleting a non-final field exercises entries-form receivers.
        obj.removeFirst = 1;
        obj.keepNext = 2;
        delete obj.removeFirst;
    }
    var result = replayCopy(obj, replayDefault);
    return result;
}
function replayRender() {
    var warm = [3350, 80, 1050, 70, 3950, 90, 6500, 100][replayPhase];
    var scratch = [];
    for (var i = 0; i < warm; i++) {
        var model = replayModel(i);
        scratch[i & 63] = [model, {label: "p" + i}];
        if (replayPhase === 0 || replayPhase === 4) replayMain(model, "warm");
    }
    var dynamicKey = ["comp", "leted"].join("");
    var digest = 2166136261, failures = 0;
    for (var n = 0; n < 100; n++) {
        var obj = replayModel(n);
        var desc = Object.getOwnPropertyDescriptor(obj, dynamicKey);
        if (!desc || desc.value !== false || obj[dynamicKey] !== false || !("completed" in obj))
            throw Error("copy " + n + " keys=" + Object.keys(obj) + " value=" + obj[dynamicKey]);
        if (n & 4) obj.replayGlobal = 900;
        var title = n & 2 ? "given" : "card";
        var expected = "false|" + title + "|7|" + (n & 4 ? 900 : replayGlobal) + (replayPhase & 4 ? "|number|render" : "|undefined|render");
        var actual;
        try { actual = replayMain(obj, "render"); }
        catch (e) {
            if (failures++ === 0)
                console.log("template threw " + e + " keys=" + Object.keys(obj) + " completed=" + desc.value);
            continue;
        }
        if (actual !== expected || replayAux(obj, "aux") !== "aux:7")
            throw Error("template " + actual + " expected " + expected);
        for (var k = 0; k < actual.length; k++)
            digest = Math.imul(digest ^ actual.charCodeAt(k), 16777619) >>> 0;
    }
    if (failures) throw Error(failures + " failed template calls");
    var expectedDigest = [1129427805, 3409662875, 905461441, 2210493851,
                          3434052537, 2124665519, 1547682981, 3268683079];
    if (digest !== expectedDigest[replayPhase]) throw Error("render digest " + digest);
    console.log("defaults template ok");
}
if (typeof replayVisit === "undefined") replayRender();
