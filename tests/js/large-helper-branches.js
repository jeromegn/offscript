// A call helper can run repeatedly through the same loop, including after
// exceptions. Its temporaries must be fresh every time.
function check(ok, label) {
    if (!ok) throw new Error(label);
}

function isLabeled(value) {
    return value !== null && typeof value === "object" &&
        typeof value.label === "function" && "id" in value;
}

function summarize(rows, visit) {
    const out = [];
    for (let i = 0; i < rows.length; ++i) {
        const row = rows[i];
        let text = "";
        try {
            // Enough independent sites to exhaust the full inlining budget.
            // The last fixed column and the dynamic columns still see
            // wrapper objects, getters and primitive values.
            const firstLabel = [
                isLabeled(row.a), isLabeled(row.b), isLabeled(row.c),
                isLabeled(row.d), isLabeled(row.e), isLabeled(row.f),
                isLabeled(row.g), isLabeled(row.h), isLabeled(row.i)
            ].indexOf(true);
            if (firstLabel >= 0) text = "#" + firstLabel;
            for (const key in row) {
                const value = row[key];
                let field;
                if (isLabeled(value)) {
                    field = value.label(value.id);
                } else if (value == null || value === true || value === false) {
                    field = value == null ? "-" : value ? "yes" : "no";
                } else {
                    const type = typeof value;
                    if (type === "string") {
                        field = value.length ? value : "empty";
                    } else if (type === "function") {
                        field = value.call(row, key);
                    } else if (type === "object") {
                        if (Array.isArray(value)) {
                            field = "";
                            for (let n = 0; n < value.length; ++n) {
                                if (n) field += "|";
                                const item = value[n];
                                if (item == null) field += "-";
                                else if (typeof item === "function") field += item(n);
                                else if (Array.isArray(item)) field += item.join(",");
                                else if (typeof item === "object") {
                                    for (const name in item) field += name + "=" + item[name];
                                } else field += item;
                            }
                        } else {
                            field = "";
                            for (const name in value) {
                                if (field) field += ",";
                                const source = value[name];
                                const entry = typeof source === "function" ? source(name) : source;
                                if (entry == null || entry === false || entry === true) {
                                    field += name + "=" + (entry == null ? "-" : +entry);
                                } else if (Array.isArray(entry)) {
                                    field += name + "=" + entry.join("|");
                                } else {
                                    field += name + "=" + entry;
                                }
                            }
                        }
                    } else {
                        field = "" + value;
                    }
                }
                if (text) text += " ";
                text += key + ":" + field;
                if (visit) visit(row, key);
            }
            out.push(text);
        } catch (e) {
            check(e instanceof Error && e.stack.includes("summarize"), "caller in stack");
            out.push("error " + e.message);
        }
    }
    return out.join(" / ");
}

let effects = 0, labels = 0;
const wrapped = new Number(3);
Object.defineProperty(wrapped, "label", {
    get() { ++labels; return id => "item" + id; }
});
wrapped.id = 7;
const data = [
    { a: 1, b: false, c: true, d: null },
    { get bad() { ++effects; throw new Error("getter"); } },
    { a: "new", b: [], c: {x: 2, y: 3, z: true, w: key => [key, key]}, d: "" },
    { a: [1, 2], b: function (key) { return this.a.length + key; } },
    { a: 0, b: 4 },
    { a: [null, n => n + 1, [3, 4], { y: 5 }] },
    { a: 3, h: "word", i: wrapped },
    { i: "plain" }
];
function visit(row, key) {
    if (key === "a" && row === data[4]) row.b = 9;
}
const expected = "a:1 b:no c:yes d:- / error getter / a:new b: c:x=2,y=3,z=1,w=w|w d:empty" +
    " / a:1|2 b:2b / a:0 b:9 / a:-|2|3,4|y=5 / #8 a:3 h:word i:item7 / i:plain";
for (let i = 0; i < 4; ++i) check(summarize(data, visit) === expected, "mixed rows");
check(effects === 4, "getter count");
check(labels === 12, "wrapper getter count");
print("ok");
