// Logical assignment to private references: the private setter returns the
// stored value, which must not be left on the operand stack of the `if`
// that guards the write.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}

class C {
  #field = true;
  #zero = 0;
  #nothing = null;
  #store = 5;
  get #accessor() { return this.#store; }
  set #accessor(value) { this.#store = value; }

  and() { return this.#field &&= false; }
  andShort() { this.#zero &&= 7; return this.#zero; }
  or() { return this.#zero ||= 9; }
  orShort() { this.#store ||= 'unused'; return this.#store; }
  nullish() { return this.#nothing ??= 'set'; }
  nullishShort() { return this.#store ??= 'unused'; }
  viaAccessor() { this.#accessor &&= 11; return this.#accessor; }
  count(n) {
    for (let i = 0; i < n; i++) {
      this.#store += 1;
      this.#store++;
    }
    return this.#store;
  }
  value() { return this.#field; }
}

const o = new C();
check(o.and(), false, 'and result');
check(o.value(), false, 'and stored');
check(o.andShort(), 0, 'and short-circuit');
check(o.or(), 9, 'or result');
check(o.orShort(), 5, 'or short-circuit');
check(o.nullish(), 'set', 'nullish result');
check(o.nullishShort(), 5, 'nullish short-circuit');
check(o.viaAccessor(), 11, 'accessor');
check(o.count(3), 17, 'compound assignment in loop');
print('private logical assignment ok');
