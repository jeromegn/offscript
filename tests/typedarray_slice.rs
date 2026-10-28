use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_slice_uses_species_and_preserves_copy_semantics() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.slice: ' + message); }
      function throwsType(f) { try { f(); } catch (error) { return error instanceof TypeError; } return false; }

      var source = new Uint16Array([10, 20, 30, 40]);
      var copy = source.slice(1, -1);
      check(copy instanceof Uint16Array && copy.length === 2 && copy[0] === 20 && copy[1] === 30,
        'default species and relative endpoints');
      copy[0] = 99; check(source[1] === 20, 'independent result storage');
      check(source.slice().length === 4 && source.slice(1).length === 3,
        'omitted end argument does not read beyond the arguments list');
      check(source.slice(Infinity).length === 0 && source.slice(-Infinity).length === 4, 'infinite endpoints');

      class Subclass extends Uint8Array {}
      var subclassSource = new Subclass([5, 6, 7]);
      var subclassCopy = subclassSource.slice(1);
      check(subclassCopy instanceof Subclass && subclassCopy instanceof Uint8Array &&
        subclassCopy.length === 2 && subclassCopy[0] === 6 && subclassCopy[1] === 7,
        'default species preserves an explicit TypedArray subclass');
      var CustomPrototype = {};
      function NewTarget(length) { return Reflect.construct(Uint8Array, [length], NewTarget); }
      NewTarget.prototype = CustomPrototype;
      var customPrototypeArray = Reflect.construct(Uint8Array, [2], NewTarget);
      check(Object.getPrototypeOf(customPrototypeArray) === CustomPrototype &&
        Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'length').get.call(customPrototypeArray) === 2,
        'TypedArray newTarget controls the instance prototype and retains its internal view');

      var nullConstructor = new Uint8Array([1, 2]);
      nullConstructor.constructor = null;
      check(throwsType(function(){nullConstructor.slice(0);}),
        'explicit null constructor is not treated as missing');

      var order = '', speciesSource = new Uint8Array([3, 4, 5, 6]);
      speciesSource.constructor = { [Symbol.species]: function(length) {
        order += 'c' + length;
        return new Int16Array(length + 1);
      }};
      var result = speciesSource.slice({valueOf:function(){order += 's'; return 1;}},
        {valueOf:function(){order += 'e'; return 3;}});
      check(order === 'sec2' && result instanceof Int16Array && result.length === 3 &&
        result[0] === 4 && result[1] === 5 && result[2] === 0, 'conversion order and cross-kind Number species');

      var overlap = new Uint8Array([10, 20, 30, 40, 50, 60]);
      overlap.constructor = { [Symbol.species]: function() { return new Uint8Array(overlap.buffer, 2); } };
      var overlapResult = overlap.slice(1, 4);
      check(overlapResult[0] === 20 && overlapResult[1] === 20 &&
        overlapResult[2] === 20 && overlapResult[3] === 60,
        'overlapping species copy reads elements in increasing order');

      var wordOverlap = new Uint16Array([10, 20, 30, 40, 50, 60]);
      wordOverlap.constructor = { [Symbol.species]: function() { return new Uint16Array(wordOverlap.buffer, 4); } };
      var wordOverlapResult = wordOverlap.slice(1, 4);
      check(wordOverlapResult[0] === 20 && wordOverlapResult[1] === 20 &&
        wordOverlapResult[2] === 20 && wordOverlapResult[3] === 60,
        'same-type multi-byte overlap copies bytes in ascending order');

      var big = new BigInt64Array([1n, 2n]);
      check(big.slice(1)[0] === 2n, 'BigInt default species');
      big.constructor = { [Symbol.species]: Uint8Array };
      check(throwsType(function(){big.slice();}), 'reject incompatible Number/BigInt species');

      var targetSource = new Uint8Array([7, 8]);
      targetSource.constructor = { [Symbol.species]: function(length) { return new Uint8Array(length - 1); } };
      check(throwsType(function(){targetSource.slice();}), 'reject undersized species result');
      targetSource.constructor[Symbol.species] = function(length) { var target = new Uint8Array(length); target.buffer.transfer(); return target; };
      check(throwsType(function(){targetSource.slice();}), 'reject detached species result');

      var detachedDuringSpecies = new Uint8Array(new ArrayBuffer(2));
      detachedDuringSpecies.constructor = { [Symbol.species]: function(length) {
        detachedDuringSpecies.buffer.transfer();
        return new Uint8Array(length);
      }};
      check(throwsType(function(){detachedDuringSpecies.slice(0);}),
        'revalidate detached source after species construction');

      var fixedBuffer = new ArrayBuffer(4, {maxByteLength: 8});
      var fixedSource = new Uint8Array(fixedBuffer, 0, 4);
      fixedSource.constructor = { [Symbol.species]: function(length) {
        fixedBuffer.resize(2);
        return new Uint8Array(length);
      }};
      check(throwsType(function(){fixedSource.slice(0);}),
        'revalidate fixed out-of-bounds source after species construction');

      var rab = new ArrayBuffer(4, {maxByteLength: 8});
      var tracking = new Uint8Array(rab); tracking.set([11, 22, 33, 44]);
      var offset = {valueOf:function(){rab.resize(2); return 1;}};
      var resizedCopy = tracking.slice(offset);
      check(resizedCopy.length === 3 && resizedCopy[0] === 22 && resizedCopy[1] === 0 &&
        resizedCopy[2] === 0, 'live indexed reads after index coercion shrinks source');

      rab.resize(4);
      tracking.constructor = { [Symbol.species]: function(length) {
        rab.resize(2);
        return new Uint8Array(length);
      }};
      var speciesShrunkCopy = tracking.slice(1);
      check(speciesShrunkCopy.length === 3 && speciesShrunkCopy[0] === 22 &&
        speciesShrunkCopy[1] === 0 && speciesShrunkCopy[2] === 0,
        'length-tracking source shrink during species clamps copy count');

      var detached = new Uint8Array(new ArrayBuffer(2)); detached.buffer.transfer();
      check(throwsType(function(){detached.slice();}), 'detached source rejected');
      check(Uint8Array.prototype.slice.name === 'slice' && Uint8Array.prototype.slice.length === 2,
        'builtin name and arity');
      print('TypedArray.slice ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.slice ok\n"
    );
}
