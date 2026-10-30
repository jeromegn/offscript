// app-classes: object-oriented application code. A shape hierarchy and a
// widget hierarchy (3-4 deep, constructors and methods calling super), an
// actor simulation updated polymorphically, mixin-composed observable models
// with accessors and private state, and iterable collections.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }
  function hashString(h, str) {
    for (var i = 0; i < str.length; i++) h = mix(h, str.charCodeAt(i));
    return h;
  }

  // ---- shapes: Shape > Shape2D > Polygon > Rect > Square; Shape2D > Ellipse > Circle
  class Shape {
    static #created = 0;
    static registry = new Map();
    static get created() { return Shape.#created; }
    static register(cls) { Shape.registry.set(cls.name, cls); return cls; }
    #id;
    constructor(name) {
      if (new.target === Shape) throw new TypeError('Shape is abstract');
      this.name = name;
      this.#id = ++Shape.#created;
      this.tags = [];
    }
    get id() { return this.#id; }
    area() { return 0; }
    perimeter() { return 0; }
    scale(k) { return this; }
    describe() { return `${this.name}#${this.#id}`; }
    toString() { return `[${this.constructor.name} ${this.describe()}]`; }
    get [Symbol.toStringTag]() { return 'Shape'; }
    static compareByArea(a, b) { return a.area() - b.area() || a.id - b.id; }
  }
  class Shape2D extends Shape {
    constructor(name, x = 0, y = 0) { super(name); this.x = x; this.y = y; }
    move(dx, dy) { this.x += dx; this.y += dy; return this; }
    describe() { return super.describe() + `@(${this.x},${this.y})`; }
    get centroid() { return [this.x, this.y]; }
  }
  class Polygon extends Shape2D {
    constructor(name, points, x, y) { super(name, x, y); this.points = points; }
    get sides() { return this.points.length; }
    perimeter() {
      var p = 0;
      for (var i = 0; i < this.points.length; i++) {
        var a = this.points[i], b = this.points[(i + 1) % this.points.length];
        p += Math.sqrt((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2);
      }
      return p;
    }
    area() {
      var s = 0;
      for (var i = 0; i < this.points.length; i++) {
        var a = this.points[i], b = this.points[(i + 1) % this.points.length];
        s += a[0] * b[1] - b[0] * a[1];
      }
      return Math.abs(s) / 2;
    }
    scale(k) { this.points = this.points.map(p => [p[0] * k, p[1] * k]); return this; }
    describe() { return super.describe() + `/${this.sides}`; }
  }
  class Rect extends Polygon {
    #w; #h;
    constructor(w, h, x, y) { super('rect', [[0, 0], [w, 0], [w, h], [0, h]], x, y); this.#w = w; this.#h = h; }
    get width() { return this.#w; }
    set width(v) { if (v < 0) throw new RangeError('negative width'); this.#w = v; this.points = [[0, 0], [v, 0], [v, this.#h], [0, this.#h]]; }
    get height() { return this.#h; }
    area() { return this.#w * this.#h; }
    perimeter() { return 2 * (this.#w + this.#h); }
    scale(k) { this.#w *= k; this.#h *= k; return super.scale(k); }
    describe() { return super.describe() + `[${this.#w}x${this.#h}]`; }
    static square(s, x, y) { return new Square(s, x, y); }
  }
  class Square extends Rect {
    constructor(s, x, y) { super(s, s, x, y); this.name = 'square'; }
    describe() { return super.describe() + '!'; }
  }
  class Ellipse extends Shape2D {
    constructor(rx, ry, x, y) { super('ellipse', x, y); this.rx = rx; this.ry = ry; }
    area() { return Math.PI * this.rx * this.ry; }
    perimeter() { return 2 * Math.PI * Math.sqrt((this.rx * this.rx + this.ry * this.ry) / 2); }
    scale(k) { this.rx *= k; this.ry *= k; return this; }
  }
  class Circle extends Ellipse {
    constructor(r, x, y) { super(r, r, x, y); this.name = 'circle'; }
    get radius() { return this.rx; }
    set radius(r) { this.rx = this.ry = r; }
    perimeter() { return 2 * Math.PI * this.rx; }
    describe() { return super.describe() + `r=${this.rx}`; }
  }
  [Rect, Square, Ellipse, Circle, Polygon].forEach(Shape.register);

  // ---- widgets: Component > Widget > Input > TextInput / NumberInput; Widget > Button > IconButton
  class Component {
    mounted = false;
    updates = 0;
    handlers = { click: () => this.updates++ };
    constructor(props) { this.props = props; }
    mount() { this.mounted = true; return this; }
    update(next) { this.updates++; this.props = Object.assign({}, this.props, next); return this; }
    render() { return `<${this.tag()}${this.attrs()}>${this.content()}</${this.tag()}>`; }
    tag() { return 'div'; }
    attrs() { return ''; }
    content() { return ''; }
  }
  class Widget extends Component {
    #visible = true;
    get visible() { return this.#visible; }
    set visible(v) { this.#visible = !!v; }
    attrs() { return this.#visible ? ' class="w"' : ' class="w hidden"'; }
    update(next) { super.update(next); if ('visible' in next) this.#visible = next.visible; return this; }
  }
  class Button extends Widget {
    tag() { return 'button'; }
    content() { return this.props.label; }
    attrs() { return super.attrs() + (this.props.disabled ? ' disabled' : ''); }
  }
  class IconButton extends Button {
    content() { return `<i>${this.props.icon}</i>` + super.content(); }
    attrs() { return super.attrs() + ` data-icon="${this.props.icon}"`; }
  }
  class Input extends Widget {
    tag() { return 'input'; }
    attrs() { return super.attrs() + ` value="${this.format(this.props.value)}"`; }
    format(v) { return String(v); }
    content() { return ''; }
  }
  class TextInput extends Input {
    format(v) { return super.format(v).trim().toLowerCase(); }
  }
  class NumberInput extends Input {
    format(v) { return Number(v).toFixed(2); }
    update(next) { return super.update(next.value !== undefined ? { ...next, value: Math.max(0, next.value) } : next); }
  }

  // ---- actors: polymorphic update over a mixed population
  class Entity { constructor(id) { this.id = id; this.hp = 100; this.x = 0; this.v = 1; } update(dt) { this.x += this.v * dt; return 0; } get alive() { return this.hp > 0; } }
  class Actor extends Entity {
    constructor(id) { super(id); this.energy = 10; }
    update(dt) { super.update(dt); this.energy = Math.min(10, this.energy + dt); return 1; }
    hit(n) { this.hp -= n; return this.alive; }
  }
  class Player extends Actor { update(dt) { var r = super.update(dt); this.x = Math.max(0, this.x); return r + 1; } }
  class Monster extends Actor {
    update(dt) { var r = super.update(dt); if (this.energy > 8) { this.energy -= 8; this.v = -this.v; } return r + 2; }
    hit(n) { return super.hit(n * 2); }
  }
  class Boss extends Monster {
    update(dt) { var r = super.update(dt); this.hp = Math.min(500, this.hp + 1); return r + 3; }
    hit(n) { return super.hit(Math.floor(n / 2)); }
  }
  class Prop extends Entity { update(dt) { return 0; } }

  // ---- mixins and observable models
  var Observable = Base => class extends Base {
    #listeners = [];
    on(fn) { this.#listeners.push(fn); return () => { this.#listeners = this.#listeners.filter(l => l !== fn); }; }
    emit(key, value) { for (var i = 0; i < this.#listeners.length; i++) this.#listeners[i](key, value, this); }
  };
  var Serializable = Base => class extends Base {
    toJSON() { var o = { type: this.constructor.name }; for (var k of this.fields()) o[k] = this[k]; return o; }
  };
  var Comparable = Base => class extends Base {
    compare(other) { var a = this.sortKey(), b = other.sortKey(); return a < b ? -1 : a > b ? 1 : 0; }
  };
  class Base { fields() { return []; } sortKey() { return 0; } }
  class Model extends Comparable(Serializable(Observable(Base))) {
    #data = {};
    #version = 0;
    static #count = 0;
    static nextId() { return ++Model.#count; }
    constructor() { super(); this.id = Model.nextId(); }
    set(key, value) { if (this.#data[key] !== value) { this.#data[key] = value; this.#version++; this.emit(key, value); } return this; }
    get(key) { return this.#data[key]; }
    get version() { return this.#version; }
    fields() { return Object.keys(this.#data); }
    static isModel(o) { return #data in o; }
  }
  class User extends Model {
    get fullName() { return `${this.get('first')} ${this.get('last')}`; }
    set fullName(v) { var p = v.split(' '); this.set('first', p[0]).set('last', p[1]); }
    sortKey() { return this.get('last') + this.get('first'); }
  }
  class Admin extends User { get level() { return this.get('level') | 0; } sortKey() { return '!' + super.sortKey(); } }

  // ---- iterable collections
  class LinkedList {
    #head = null; #size = 0;
    push(v) { var n = { v: v, next: null }; if (!this.#head) this.#head = n; else { var c = this.#head; while (c.next) c = c.next; c.next = n; } this.#size++; return this; }
    get size() { return this.#size; }
    *[Symbol.iterator]() { for (var n = this.#head; n; n = n.next) yield n.v; }
  }
  class Range {
    constructor(a, b, step = 1) { this.a = a; this.b = b; this.step = step; }
    [Symbol.iterator]() {
      var i = this.a, b = this.b, step = this.step;
      return { next: () => i < b ? { value: (i += step) - step, done: false } : { value: undefined, done: true } };
    }
  }

  var shapes, widgets, actors;

  return {
    setup: function () {
      var rng = makeRng(2024), i;
      shapes = [];
      for (i = 0; i < 1500; i++) {
        var k = Math.floor(rng() * 5), a = 1 + Math.floor(rng() * 20), b = 1 + Math.floor(rng() * 20), x = Math.floor(rng() * 100), y = Math.floor(rng() * 100);
        shapes.push(k === 0 ? new Rect(a, b, x, y) : k === 1 ? Rect.square(a, x, y) : k === 2 ? new Circle(a, x, y) : k === 3 ? new Ellipse(a, b, x, y)
          : new Polygon('tri', [[0, 0], [a, 0], [0, b]], x, y));
      }
      widgets = [];
      for (i = 0; i < 400; i++) {
        var w = i % 4;
        widgets.push(w === 0 ? new Button({ label: 'ok' + i }) : w === 1 ? new IconButton({ label: 'go' + i, icon: 'arrow' + (i % 5) })
          : w === 2 ? new TextInput({ value: '  Hello World ' + i + ' ' }) : new NumberInput({ value: i * 1.5 - 10 }));
        widgets[i].mount();
      }
      actors = [];
      for (i = 0; i < 1200; i++) {
        var c = i % 6;
        actors.push(c < 2 ? new Player(i) : c < 4 ? new Monster(i) : c === 4 ? new Prop(i) : new Boss(i));
      }
    },
    run: function () {
      var i, j, s, out = {};
      // 1. polymorphic geometry
      var area = 0, perim = 0, desc = 0;
      for (i = 0; i < shapes.length; i++) {
        s = shapes[i];
        area += s.area(); perim += s.perimeter(); desc += s.describe().length;
        if (i % 10 === 0) s.scale(2).scale(0.5);
      }
      var sorted = shapes.slice().sort(Shape.compareByArea);
      var byClass = {};
      for (i = 0; i < shapes.length; i++) { var cn = shapes[i].constructor.name; byClass[cn] = (byClass[cn] || 0) + 1; }
      var isRect = 0, isEll = 0, isPoly = 0, str = 0;
      for (i = 0; i < shapes.length; i++) {
        s = shapes[i];
        if (s instanceof Rect) isRect++;
        if (s instanceof Ellipse) isEll++;
        if (s instanceof Polygon) isPoly++;
        if (i % 50 === 0) str += String(s).length + Object.prototype.toString.call(s).length;
      }
      out.shapes = [area.toFixed(3), perim.toFixed(3), desc, sorted[0].id, sorted[sorted.length - 1].id, JSON.stringify(byClass), isRect, isEll, isPoly, str, Shape.created > 0].join(',');
      // 2. widgets
      var html = 0, hash = 2166136261;
      for (j = 0; j < 3; j++) {
        for (i = 0; i < widgets.length; i++) {
          var wd = widgets[i];
          wd.update(wd instanceof NumberInput ? { value: i - 100 + j * 20 } : { visible: (i + j) % 5 !== 0 });
          if ((i & 7) === 0) wd.handlers.click();
          var r = wd.render();
          html += r.length;
          if (i % 40 === 0) hash = hashString(hash, r);
        }
      }
      out.widgets = html + ':' + hash.toString(16);
      // 3. actors
      var score = 0, alive = 0;
      for (var tick = 0; tick < 12; tick++) {
        for (i = 0; i < actors.length; i++) {
          var a = actors[i];
          score += a.update(0.5);
          if (a instanceof Actor && (i + tick) % 9 === 0) a.hit(7);
        }
      }
      for (i = 0; i < actors.length; i++) {
        if (actors[i].alive) alive++;
        actors[i].hp = 100; actors[i].x = 0; actors[i].energy = 10; actors[i].v = 1;   // reset: run() is repeatable
      }
      out.actors = score + ':' + alive;
      // 4. mixin models
      var models = [], events = 0, rng = makeRng(31);
      for (i = 0; i < 300; i++) {
        var m = i % 7 === 0 ? new Admin() : new User();
        m.on(function (key, value, self) { events += key.length; });
        m.fullName = 'First' + (i * 7 % 31) + ' Last' + (i * 13 % 17);
        m.set('age', Math.floor(rng() * 80)).set('age', Math.floor(rng() * 80));
        if (m instanceof Admin) m.set('level', i % 5);
        models.push(m);
      }
      models.sort((p, q) => p.compare(q) || p.id - q.id);
      var jsonLen = JSON.stringify(models.slice(0, 100)).length;
      var brand = models.filter(Model.isModel).length + (Model.isModel({}) ? 1000 : 0);
      out.models = [events, jsonLen, brand, models[0].fullName, models[299].fullName, models.reduce((n, m2) => n + m2.version, 0)].join(',');
      // 5. iterables
      var list = new LinkedList();
      for (i = 0; i < 400; i++) list.push(i * 3 % 101);
      var viaSpread = [...list], viaFrom = Array.from(new Range(0, 2000, 7)), sum = 0;
      for (var v of new Range(0, 3000, 3)) sum += v;
      var [p0, p1, ...rest] = list;
      out.iter = [viaSpread.length, viaFrom.length, sum, p0 + p1, rest.length, list.size].join(',');
      return out;
    },
    check: function (o) { return [o.shapes, o.widgets, o.actors, o.models, o.iter].join('|'); }
  };
})();
