class Base {
  constructor(value) { this.value = value; }
}
class Derived extends Base {
  constructor(value) {
    var initialize = () => { var exact = 0n; super(value); return () => [this.value, new.target, exact]; };
    var read = initialize();
    if (read()[0] !== value || read()[1] !== Derived || read()[2] !== 0n) throw Error('eager super tree');
    this.read = read;
  }
}
for (var i = 0; i < 4; i++) {
  var instance = new Derived(i);
  if (instance.value !== i || instance.read()[0] !== i) throw Error('super result');
}
print('eager super ok');
