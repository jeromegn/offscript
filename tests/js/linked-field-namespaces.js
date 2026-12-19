// Each constructor needs its own shape even when the runtime prelude has
// a field cache at the same ordinal. Keep the declarations in one unit.
const constructors = [
  function C0(x) { this.x = x; this.y = x + 1; this.k0 = x + 2; },
  function C1(x) { this.x = x; this.y = x + 1; this.k1 = x + 2; },
  function C2(x) { this.x = x; this.y = x + 1; this.k2 = x + 2; },
  function C3(x) { this.x = x; this.y = x + 1; this.k3 = x + 2; },
  function C4(x) { this.x = x; this.y = x + 1; this.k4 = x + 2; },
  function C5(x) { this.x = x; this.y = x + 1; this.k5 = x + 2; },
  function C6(x) { this.x = x; this.y = x + 1; this.k6 = x + 2; },
  function C7(x) { this.x = x; this.y = x + 1; this.k7 = x + 2; },
  function C8(x) { this.x = x; this.y = x + 1; this.k8 = x + 2; },
  function C9(x) { this.x = x; this.y = x + 1; this.k9 = x + 2; },
  function C10(x) { this.x = x; this.y = x + 1; this.k10 = x + 2; },
  function C11(x) { this.x = x; this.y = x + 1; this.k11 = x + 2; },
  function C12(x) { this.x = x; this.y = x + 1; this.k12 = x + 2; },
  function C13(x) { this.x = x; this.y = x + 1; this.k13 = x + 2; },
  function C14(x) { this.x = x; this.y = x + 1; this.k14 = x + 2; },
  function C15(x) { this.x = x; this.y = x + 1; this.k15 = x + 2; },
];
for (let n = 0; n < 3; n++) {
  for (let i = 0; i < constructors.length; i++) {
    const C = constructors[i];
    const value = new C(n);
    if (value.x !== n || value.y !== n + 1 || value["k" + i] !== n + 2 ||
        Object.keys(value).join(",") !== "x,y,k" + i) {
      throw new Error("field cache at " + i);
    }
  }
}
