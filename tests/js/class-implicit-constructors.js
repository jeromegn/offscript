// Classes without an explicit constructor, constructed often enough to tier
// up the code around them: arguments forwarded by an implicit derived
// constructor, field-only classes, static-only classes.
var log = [];
class Base { constructor(a, b, ...rest) { this.a = a; this.b = b; this.rest = rest.length; this.target = new.target.name; } }
class Forward extends Base {}
class Forward2 extends Forward { c = this.a + this.b; }
class OnlyFields { x = 1; y = [this.x]; z = () => this.x; }
class OnlyStatic { static count = 0; static bump() { return ++OnlyStatic.count; } }
class FieldsFromBase extends OnlyFields { w = this.y.length; }
function work(n) {
  var sum = 0;
  for (var i = 0; i < n; i++) {
    var f = new Forward(i, 2, 3, 4);
    var g = new Forward2(i, 1);
    var o = new OnlyFields();
    var h = new FieldsFromBase();
    sum += f.a + f.b + f.rest + g.c + o.z() + o.y[0] + h.w;
    OnlyStatic.bump();
  }
  return sum;
}
for (var round = 0; round < 30; round++) log.push(work(200));
console.log(log[0], log[29], OnlyStatic.count);
var f = new Forward(1, 2);
console.log(f.target, Object.keys(f).join(), Object.keys(new Forward2(1, 2)).join(), Object.keys(new FieldsFromBase()).join());
try { Forward(); } catch (e) { console.log(e.constructor.name); }
try { new OnlyStatic().constructor === OnlyStatic && console.log('static ok'); } catch (e) { console.log(e.constructor.name); }
console.log(Forward.length, Forward2.length, OnlyFields.length, Forward.name);
