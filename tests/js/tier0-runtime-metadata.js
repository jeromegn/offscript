// Canonical runtime strings must keep their offsets through direct preparation,
// linked units and native promotion, including exact UTF-16 key comparison.
var metadataKeys = ["length", "name", "prototype", "constructor", "toString",
                    "valueOf", "undefined", "NaN", "Infinity", "\u0000",
                    "n\u0000ame", "\u03bb", "\ud83d\ude00"];
var metadataObject = Object.create(null);
for (var metadataIndex = 0; metadataIndex < metadataKeys.length; metadataIndex++) {
    Object.defineProperty(metadataObject, metadataKeys[metadataIndex], {
        value: metadataIndex + 1, writable: true, enumerable: true, configurable: true
    });
}
function metadataRead(object, key) { return object[key]; }
for (var metadataTurn = 0; metadataTurn < 8; metadataTurn++) {
    for (var metadataIndex = 0; metadataIndex < metadataKeys.length; metadataIndex++) {
        if (metadataRead(metadataObject, metadataKeys[metadataIndex]) !== metadataIndex + 1)
            throw new Error("canonical runtime key changed");
    }
}
if (Object.keys(metadataObject).join("|") !== metadataKeys.join("|"))
    throw new Error("canonical key ordering changed");
var metadataMapped = [1, 2, 3].map(function (value) { return value + 2; });
if (metadataMapped.join(",") !== "3,4,5") throw new Error("runtime function table changed");
var metadataDescriptor = Object.getOwnPropertyDescriptor(metadataObject, "name");
if (!metadataDescriptor.enumerable || metadataDescriptor.value !== 2)
    throw new Error("runtime descriptor changed");
try { metadataObject.name(); throw new Error("missing TypeError"); }
catch (metadataError) { if (!(metadataError instanceof TypeError)) throw metadataError; }
print("runtime metadata ok");
