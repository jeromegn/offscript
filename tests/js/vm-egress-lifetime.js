// Referencing Response installs the Fetch prelude and its VM hooks.
const first = new Response("\ufeffone", {
  status: 201,
  headers: { "content-type": "text/plain", "x-id": "a" },
});
const egress = __es.vm_egress;
egress([undefined, type => type.startsWith("text/")], 2);
const a = egress(first, 3);
const b = egress(new Response("two", { status: 202 }), 3);
const bytes = egress(new Response("three", {
  headers: { "content-type": "application/octet-stream" },
}), 3);
const empty = egress(new Response(null, { status: 204 }), 3);

// Results may overlap during a batch or a microtask drain.
if (a === b || b === bytes || bytes === empty) throw Error("shared egress tuple");
if (!first.bodyUsed || a[0] !== 201 || a[1].join() !== "content-type,text/plain,x-id,a"
    || a[2] !== "one") throw Error("earlier response was overwritten");
if (b[0] !== 202 || b[2] !== "two") throw Error("string body");
if (bytes[2] !== null || empty[0] !== 204 || empty[2] !== "") throw Error("body flag");
