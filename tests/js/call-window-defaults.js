// A default parameter only substitutes for undefined. The receiver and
// arguments stay observable if the body reads them.
function numericDefault(value = -0) { return value; }
function replaceable(value = 19) { return value; }
let selected = replaceable;
let effects = 0;
function dynamicDefault(value = ++effects) { return value; }
const values = [undefined, null, false, '', NaN, -0, 8];
for (let round = 0; round < 24; ++round) {
  for (let i = 0; i < values.length; ++i) {
    const value = values[i];
    if (!Object.is(numericDefault(value), i === 0 ? -0 : value)) throw Error('default');
  }
  if (round === 12) selected = dynamicDefault;
  const result = selected();
  if (result !== (round < 12 ? 19 : round - 11)) throw Error('replacement');
}
const make = field => ({field});
function assign(obj, value) { obj.field = value; return obj; }
function withThis(value) { this.field = value; return this; }
const left = make(1), right = make(2);
for (let i = 0; i < 24; ++i) {
  if (assign(left, i) !== left || withThis.call(right, i + 1) !== right ||
      left.field !== i || right.field !== i + 1) throw Error('receiver');
}
console.log(effects, left.field, right.field);
