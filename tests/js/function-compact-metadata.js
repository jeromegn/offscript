function check(value, message) { if (!value) throw Error(message); }
function ordinary(a, b) { this.value = a + b; }
var original = ordinary.prototype;
function twin(a, b) {}
check(twin.prototype !== original && twin.prototype.constructor === twin, 'shared shape independent values');
check(original.constructor === ordinary, 'constructor identity');
check(ordinary.prototype === original && ordinary.length === 2, 'compact metadata reads');
check(ordinary['proto' + 'type'] === original, 'computed metadata read');
function constructOrdinary() { return new ordinary(2, 3); }
for (var i = 0; i < 4; i++) check(constructOrdinary().value === 5, 'first construction');
ordinary.prototype = { marker: 7 };
check(constructOrdinary().marker === 7, 'constructor cache after prototype write');
Object.defineProperty(ordinary, 'prototype', { value: original, writable: false });
check(Object.getPrototypeOf(constructOrdinary()) === original, 'descriptor cache after reconfigure');
var keys = Object.getOwnPropertyNames(ordinary);
check(keys.indexOf('length') < keys.indexOf('name') && keys.indexOf('name') < keys.indexOf('prototype'), 'metadata order');
check(Object.getOwnPropertyDescriptor(ordinary, 'length').configurable, 'length flags');
check(!Object.getOwnPropertyDescriptor(ordinary, 'prototype').writable, 'prototype flags');
function strict(a) { 'use strict'; return a; }
var strictPrototype = strict.prototype;
check(!Object.prototype.hasOwnProperty.call(strict, 'caller'), 'strict caller');
var receiver = { id: 19 };
Object.defineProperty(strict, 'custom', { get: function() { return this.id; } });
Object.setPrototypeOf(receiver, strict);
check(receiver.custom === 19, 'inherited accessor receiver');
check(strict.prototype === strictPrototype, 'reflection keeps prototype');
var bound = strict.bind(null, 1);
check(bound.length === 0 && bound.name === 'bound strict' && bound() === 1, 'bound metadata');
class Base {}
class Derived extends Base {}
check(!Object.getOwnPropertyDescriptor(Base, 'prototype').writable, 'class prototype flags');
check(new Derived() instanceof Base, 'class constructor cache');
function* generator() { yield 17; }
var generatorPrototype = generator.prototype;
check(generator().next().value === 17 && generator.prototype === generatorPrototype, 'generator prototype');
var arrow = (x) => x;
check(arrow.length === 1 && !Object.prototype.hasOwnProperty.call(arrow, 'prototype'), 'arrow metadata');
Object.defineProperty(arrow, 'length', { get: function() { return 11; } });
check(arrow.length === 11, 'metadata accessor');
delete arrow.length;
check(arrow.length === 0, 'inherited deleted length');
print('function compact metadata ok');
