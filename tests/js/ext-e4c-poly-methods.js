'use strict';
// Method calls that see two classes at one site keep their receivers,
// prototype changes, getters and a third class after tier-up.
class PmCircle { constructor(r) { this.r = r; } area() { return 3 * this.r * this.r; } name() { return 'circle' + this.r; } }
class PmSquare { constructor(s) { this.s = s; } area() { return this.s * this.s; } name() { return 'square' + this.s; } }
class PmTriangle { constructor(b) { this.b = b; } area() { return this.b * 2; } name() { return 'triangle' + this.b; } }
function pmArea(shape) { return shape.area(); }
function pmName(shape) { return shape.name(); }
function pmSum(list) { let s = 0; for (let i = 0; i < list.length; i++) s += list[i].area(); return s; }
const pmList = [];
for (let i = 0; i < 40; i++) pmList.push(i % 2 ? new PmCircle(i) : new PmSquare(i));
let pmTotal = 0;
for (let r = 0; r < 600; r++) pmTotal += pmSum(pmList) + pmArea(pmList[r % 40]);
console.log('two classes', pmTotal, pmName(pmList[3]), pmName(pmList[4]));
// The receiver is the object the method was read from.
class PmCounter { constructor() { this.n = 0; } bump() { this.n++; return this; } }
class PmLogger { constructor() { this.log = []; } bump() { this.log.push(this.log.length); return this; } }
function pmBump(o) { return o.bump(); }
const pmC = new PmCounter(), pmL = new PmLogger();
let pmSame = true;
for (let r = 0; r < 3000; r++) { const o = (r & 1) ? pmC : pmL; pmSame = pmSame && pmBump(o) === o; }
console.log('receivers', pmSame, pmC.n, pmL.log.length);
// A third class, then a replaced prototype method, after tier-up.
const pmMore = pmList.concat([new PmTriangle(5), new PmTriangle(6)]);
let pmThird = 0;
for (let r = 0; r < 300; r++) pmThird += pmSum(pmMore);
PmSquare.prototype.area = function () { return -1; };
console.log('third class', pmThird, pmSum(pmList), pmArea(new PmSquare(3)), pmName(new PmTriangle(1)));
// An own property and a getter shadow the prototype's method.
const pmOwn = new PmCircle(2);
pmOwn.area = () => 'own';
const pmGetter = Object.defineProperty(new PmCircle(3), 'area', { get() { return function () { return 'got' + this.r; }; } });
console.log('shadowed', pmArea(pmOwn), pmArea(pmGetter));
// Primitive and missing receivers through one site.
String.prototype.pmTag = function () { return 'str:' + typeof this; };
Number.prototype.pmTag = function () { return 'num:' + typeof this; };
function pmTag(v) { return v.pmTag(); }
let pmTags = '';
for (let r = 0; r < 2000; r++) { const t = pmTag((r & 1) ? 'x' : 7); if (r > 1997) pmTags += t + ' '; }
let pmMissing = '';
try { pmTag({}); } catch (e) { pmMissing = e.constructor.name; }
console.log('primitives', pmTags, pmMissing);
