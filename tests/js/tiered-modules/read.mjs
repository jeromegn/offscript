import { value } from "../tiered-modules.mjs";

export function read() {
    return value;
}

export function overwrite(next) {
    value = next;
}

export function readAfterGetter(object) {
    return object.number + value;
}

export function bareThis() {
    return this;
}

export function url() {
    return import.meta.url;
}

export function dynamic() {
    return import("./sibling.mjs");
}

for (let i = 0; i < 4; i++) {
    try {
        read();
        throw Error("cycle read bypassed TDZ");
    } catch (error) {
        if (!(error instanceof ReferenceError)) throw error;
        if (i === 0) console.log("cycle", error.name);
    }
}
