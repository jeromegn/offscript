use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn arraybuffer_slice_copies_bytes_and_observes_species_and_conversion_order() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('ArrayBuffer.slice: '+message); }
      function throws(f, C) { try { f(); } catch (error) { return error instanceof C; } return false; }

      var buffer = new ArrayBuffer(5), bytes = new Uint8Array(buffer);
      bytes.set([10,20,30,40,50]);
      var copy = buffer.slice(1, -1), copied = new Uint8Array(copy);
      check(copy !== buffer && copy.byteLength === 3, 'new independent buffer');
      check(copied[0] === 20 && copied[1] === 30 && copied[2] === 40, 'range copy');
      copied[0] = 99; check(bytes[1] === 20, 'independent storage');
      check(buffer.slice(-2).byteLength === 2 && buffer.slice(3, 1).byteLength === 0, 'relative and empty ranges');
      check(buffer.slice(-Infinity, Infinity).byteLength === 5, 'infinite endpoints');

      var trace = '', source = new ArrayBuffer(4);
      new Uint8Array(source).set([1,2,3,4]);
      var sourceSpecies = { [Symbol.species]: function(length){ trace += 'n'; return new ArrayBuffer(length); } };
      Object.defineProperty(source, 'constructor', {get:function(){ trace += 'c'; return sourceSpecies; }});
      var start = {valueOf:function(){trace += 's'; return 1;}};
      var end = {valueOf:function(){trace += 'e'; return 3;}};
      var speciesCopy = ArrayBuffer.prototype.slice.call(source, start, end);
      check(trace === 'secn' && new Uint8Array(speciesCopy)[0] === 2 && new Uint8Array(speciesCopy)[1] === 3,
        'endpoint conversion then constructor lookup and construction');

      var speciesBuffer = new ArrayBuffer(3);
      var speciesKey = Symbol.species;
      speciesBuffer.constructor = { [speciesKey]: function(length) { return new ArrayBuffer(length + 1); } };
      check(speciesBuffer.slice().byteLength === 4, 'species result');
      speciesBuffer.constructor[speciesKey] = function() { return {}; };
      check(throws(function(){speciesBuffer.slice();}, TypeError), 'species result must be an ArrayBuffer');
      speciesBuffer.constructor[speciesKey] = function(length) { return new ArrayBuffer(length - 1); };
      check(throws(function(){speciesBuffer.slice();}, TypeError), 'species result must be large enough');
      speciesBuffer.constructor[speciesKey] = function() { return speciesBuffer; };
      check(throws(function(){speciesBuffer.slice();}, TypeError), 'species result cannot be source');
      speciesBuffer.constructor[speciesKey] = Function.prototype;
      check(throws(function(){speciesBuffer.slice();}, TypeError), 'species must be constructible');
      check(ArrayBuffer[Symbol.species] === ArrayBuffer, 'default species');
      check(ArrayBuffer.prototype.slice.name === 'slice' && ArrayBuffer.prototype.slice.length === 2,
        'builtin metadata');
      check(throws(function(){new ArrayBuffer.prototype.slice();}, TypeError), 'method is not a constructor');
      var descriptor = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'slice');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      var speciesDescriptor = Object.getOwnPropertyDescriptor(ArrayBuffer, Symbol.species);
      check(!speciesDescriptor.enumerable && speciesDescriptor.configurable &&
        speciesDescriptor.get.name === 'get [Symbol.species]' && speciesDescriptor.get.length === 0,
        'species getter descriptor');
      var startCoercions = 0;
      check(throws(function(){ArrayBuffer.prototype.slice.call({}, {valueOf:function(){startCoercions++;return 0;}});}, TypeError) &&
        startCoercions === 0, 'receiver brand check precedes endpoint conversion');

      var detachedSource = new ArrayBuffer(2); detachedSource.transfer();
      var detachedStartCoercions = 0;
      check(throws(function(){ detachedSource.slice({valueOf:function(){detachedStartCoercions++;return 0;}}); }, TypeError) &&
        detachedStartCoercions === 0, 'detached receiver check precedes endpoint conversion');
      var reentrantSource = new ArrayBuffer(2), speciesAfterDetach = 0;
      reentrantSource.constructor = { [speciesKey]: function(length) { speciesAfterDetach++; return new ArrayBuffer(length); } };
      check(throws(function(){ reentrantSource.slice({valueOf:function(){reentrantSource.transfer();return 0;}}); }, TypeError) &&
        speciesAfterDetach === 1, 'source detachment during endpoint coercion is checked after species construction');
      var detachedTargetSource = new ArrayBuffer(2);
      detachedTargetSource.constructor = { [speciesKey]: function(length) { var target = new ArrayBuffer(length); target.transfer(); return target; } };
      check(throws(function(){ detachedTargetSource.slice(); }, TypeError), 'detached species target is rejected');

      var resized = new ArrayBuffer(4, {maxByteLength:8}), resizedBytes = new Uint8Array(resized);
      resizedBytes.set([11,22,33,44]);
      resized.constructor = { [speciesKey]: function(length) { resized.resize(3); return new ArrayBuffer(length); } };
      var partiallyCopied = new Uint8Array(resized.slice(2));
      check(partiallyCopied.length === 2 && partiallyCopied[0] === 33 && partiallyCopied[1] === 0,
        'shrink during species construction copies available bytes and preserves zero fill');
      resized.resize(4);
      resized.constructor[speciesKey] = function(length) { resized.resize(1); return new ArrayBuffer(length); };
      var noAvailableBytes = new Uint8Array(resized.slice(2));
      check(noAvailableBytes.length === 2 && noAvailableBytes[0] === 0 && noAvailableBytes[1] === 0,
        'shrink before copy leaves target bytes zero-filled');

      var overlapBuffer = new ArrayBuffer(5), overlapBytes = new Uint8Array(overlapBuffer);
      overlapBytes.set([1,2,3,4,5]);
      JAWSM.ArrayBufferCopyBytes(overlapBuffer, 0, overlapBuffer, 1, 4);
      check(overlapBytes[0] === 1 && overlapBytes[1] === 1 && overlapBytes[2] === 2 &&
        overlapBytes[3] === 3 && overlapBytes[4] === 4, 'bulk copy preserves overlapping-range semantics');

      var savedSymbol = Symbol, symbolSource = new ArrayBuffer(1);
      symbolSource.constructor = { [speciesKey]: function(length) { return new ArrayBuffer(length + 1); } };
      Symbol = {species:'overridden'};
      var symbolStableCopy = symbolSource.slice();
      Symbol = savedSymbol;
      check(symbolStableCopy.byteLength === 2, 'species lookup uses the captured intrinsic symbol');
      print('ArrayBuffer.slice ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "ArrayBuffer.slice ok\n"
    );
}
