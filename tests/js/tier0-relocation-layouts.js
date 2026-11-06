// Exercise relocated names, strings, jumps and per-iteration/catch layouts.
function relocationClosures(seed) {
    var closures = [];
    for (let index = 0; index < 4; index++) {
        if (index === 1) continue;
        let label = index === 0 ? "" : "\u{1f642}";
        closures.push(function relocationValue() {
            return label + ":" + (seed + index);
        });
    }
    try {
        throw { step: seed + 1 };
    } catch ({ step }) {
        closures.push(() => "caught:" + step);
    } finally {
        seed += 10;
    }
    return closures;
}
var relocated = relocationClosures(7);
var actual = relocated.map(function (value) { return value(); }).join("|");
if (actual !== ":17|\u{1f642}:19|\u{1f642}:20|caught:8") throw new Error(actual);
function relocationEmpty(flag) {
    switch (flag) {
        case 0: return "";
        case 1: return "nonempty";
        default: return null;
    }
}
if (relocationEmpty(0) !== "" || relocationEmpty(1) !== "nonempty" || relocationEmpty(2) !== null) {
    throw new Error("relocated string branches");
}
print("tier0 relocation layouts passed");
