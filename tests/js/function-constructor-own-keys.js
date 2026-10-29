// Built-in constructors define length before name, as the spec requires.
var names = Object.getOwnPropertyNames(Function);
var lengthIndex = names.indexOf('length');
var nameIndex = names.indexOf('name');
if (lengthIndex < 0 || nameIndex !== lengthIndex + 1) {
  throw new Error('length must precede name on Function: ' + names.join());
}
