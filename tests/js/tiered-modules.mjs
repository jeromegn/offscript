import {
    read, readAfterGetter, overwrite, dynamic, url, bareThis,
} from "./tiered-modules/reexport.mjs";
import * as ns from "./tiered-modules/reexport.mjs";

export let value = 1;
export function change() {
    value++;
}

function replaceParts(extra, text) {
    let result = "";
    for (let part of text.split(".")) {
        result += extra[part] || part;
    }
    return result.replace(/ /g, "_");
}

const nullPrototype = Object.create(null);
nullPrototype.a = "first part";
for (let i = 0; i < 8; i++) {
    const before = value;
    if (read() !== before || ns.read() !== before) throw Error("stale import");
    try {
        overwrite(100);
        throw Error("import write succeeded");
    } catch (error) {
        if (!(error instanceof TypeError) || value !== before) throw error;
    }
    let gets = 0;
    const object = {
        get number() {
            gets++;
            change();
            return 100;
        },
    };
    if (readAfterGetter(object) !== 101 + before || gets !== 1) throw Error("getter order");
    if (bareThis() !== undefined) throw Error("module function lost strictness");
    if (replaceParts(nullPrototype, "a.b") !== "first_partb") throw Error("module loop binding");
    if (!url().endsWith("/tiered-modules/read.mjs")) throw Error("wrong import.meta");
    if ((await dynamic()).answer !== 42) throw Error("dynamic import referrer");
}
console.log("live imports", value, ns.read());
