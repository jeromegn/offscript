// Property keys are canonical data offsets. Computed keys must resolve to the
// same offsets as literals, whether the name is the runtime's (length, value,
// small indices) or the program's own, and names must read back from their
// offsets, including long and non-ASCII ones that bypass the name cache.
// Script units (docs/runtime-split.md) keep their names in a second table.
function check(ok, label) { if (!ok) throw new Error(label); }

var o = {};
o["prog" + "ramOnly"] = 1;
o["len" + "gth"] = 2;
o["val" + "ue"] = 3;
o[String(7)] = 4;
var long = "a_property_name_longer_than_sixty_four_code_units_" + "xxxxxxxxxxxxxxxxxxxxxxxx";
o[long] = 5;
o["été" + "😀"] = 6;
check(o.programOnly === 1 && o.length === 2 && o.value === 3, "literal keys");
check(o[7] === 4 && o["7"] === 4, "small index key");
check(o.a_property_name_longer_than_sixty_four_code_units_xxxxxxxxxxxxxxxxxxxxxxxx === 5, "long key");
check(o["été😀"] === 6, "non-ASCII key");
print(Object.keys(o).join(","));

var seen = [];
for (var key in { anotherProgramName: 1, length: 2, "été😀": 3 }) seen.push(key);
print(seen.join(","));
check(JSON.stringify({ programOnly: 1, value: [1] }) === '{"programOnly":1,"value":[1]}', "JSON names");
check("programOnly" in o && !("programonly" in o), "membership");
