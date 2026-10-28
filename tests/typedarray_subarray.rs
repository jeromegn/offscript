use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_subarray_species_aliasing_and_resizable_views() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.subarray: ' + message); }
      function typeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      var method = Uint8Array.prototype.subarray;
      var descriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'subarray');
      check(method.name === 'subarray' && method.length === 2 && descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'metadata');
      check(typeError(function(){ method.call({}, 0); }), 'receiver brand check');
      check(typeError(function(){ new method(0); }), 'not constructible');

      var buffer = new ArrayBuffer(5), bytes = new Uint8Array(buffer);
      bytes.set([10,20,30,40,50]);
      var view = bytes.subarray(1, -1);
      check(view instanceof Uint8Array && view.buffer === buffer && view.byteOffset === 1 && view.length === 3 && view[0] === 20 && view[2] === 40, 'shared view and relative indices');
      view[1] = 99;
      check(bytes[2] === 99, 'writes alias source storage');
      check(bytes.subarray(4, 2).length === 0 && bytes.subarray(-20).length === 5, 'clamped and empty ranges');

      var order = '';
      var ordered = bytes.subarray({valueOf:function(){order += 'b'; return 1;}}, {valueOf:function(){order += 'e'; return 3;}});
      check(order === 'be' && ordered.length === 2, 'begin then end coercion');
      check(bytes.subarray(1, null).length === 0, 'null end converts to zero');
      var undefinedConstructorView = new Uint8Array([7,8]);
      undefinedConstructorView.constructor = undefined;
      var undefinedConstructorSub = undefinedConstructorView.subarray(1);
      check(undefinedConstructorSub instanceof Uint8Array && undefinedConstructorSub.buffer === undefinedConstructorView.buffer &&
            undefinedConstructorSub[0] === 8, 'undefined constructor falls back to the matching intrinsic');
      var speciesSeen;
      class Custom extends Uint8Array {}
      Object.defineProperty(bytes, 'constructor', { configurable:true, get:function(){order += 'c'; return { get [Symbol.species]() { order += 's'; return Custom; } }; }});
      order = '';
      var custom = bytes.subarray(1, 3);
      speciesSeen = custom instanceof Custom && custom.buffer === buffer && custom.byteOffset === 1 && custom.length === 2;
      check(order === 'cs' && speciesSeen, 'species order and custom constructor');
      var shortResult = new Uint8Array(0);
      Object.defineProperty(bytes, 'constructor', { configurable:true, value:{ [Symbol.species]: function(){ return shortResult; } } });
      check(bytes.subarray(0, 4) === shortResult, 'species result need not meet requested length');
      var validateSource = new Uint8Array([1,2]);
      var detachedResultBuffer = new ArrayBuffer(2), detachedResult = new Uint8Array(detachedResultBuffer);
      detachedResultBuffer.transfer();
      validateSource.constructor = { [Symbol.species]: function(){ return detachedResult; } };
      check(typeError(function(){ validateSource.subarray(0, 1); }), 'detached species result rejected');
      var resultOobBuffer = new ArrayBuffer(4, {maxByteLength:8}), resultOob = new Uint8Array(resultOobBuffer, 0, 4);
      resultOobBuffer.resize(2);
      validateSource.constructor = { [Symbol.species]: function(){ return resultOob; } };
      check(typeError(function(){ validateSource.subarray(0, 1); }), 'out-of-bounds species result rejected');

      var resizable = new ArrayBuffer(4, {maxByteLength:8}), tracking = new Uint16Array(resizable);
      tracking.set([0x1234, 0x5678]);
      var trackingSub = tracking.subarray(1);
      var explicitUndefinedSub = tracking.subarray(1, undefined);
      var nullEndSub = tracking.subarray(1, null);
      check(trackingSub.length === 1 && trackingSub.byteOffset === 2 && explicitUndefinedSub.length === 1 && nullEndSub.length === 0,
            'omitted and undefined ends track while null is converted to zero');
      resizable.resize(8);
      check(trackingSub.length === 3 && explicitUndefinedSub.length === 3 && trackingSub[0] === 0x5678 && nullEndSub.length === 0,
            'omitted and undefined ends preserve length tracking while null makes a fixed view');
      var fixedSub = tracking.subarray(0, 1);
      check(fixedSub.length === 1, 'explicit end creates fixed length view');
      resizable.resize(1);
      check(fixedSub.length === 0 && fixedSub.byteLength === 0, 'fixed result becomes out of bounds');
      resizable.resize(8);
      check(fixedSub.length === 1 && trackingSub.length === 3, 'fixed view recovers after regrowth');

      var bigint = new BigInt64Array([1n,2n,3n]);
      check(bigint.subarray(1)[0] === 2n, 'BigInt view kind');
      var wrongSpecies = function(b,o,n){ return new Uint8Array(b,o,n); };
      wrongSpecies[Symbol.species] = wrongSpecies;
      bigint.constructor = wrongSpecies;
      check(typeError(function(){ bigint.subarray(0,1); }), 'incompatible species content type');

      // A detached source snapshots a zero length, still coerces start, and
      // reaches the default typed-array constructor, which then rejects it.
      var detachedBuffer = new ArrayBuffer(8), detachedView = new Uint8Array(detachedBuffer);
      detachedBuffer.transfer();
      order = '';
      check(typeError(function(){ detachedView.subarray({valueOf:function(){order += 'b'; return 0;}}); }) && order === 'b',
            'detached source coerces start before default construction throws');

      // Coercing end may detach the captured buffer. The species constructor
      // must still run with the original offset and requested length; its
      // returned TypedArray need not be as long as that request.
      var detachDuringEnd = new ArrayBuffer(16), floatView = new Float64Array(detachDuringEnd, 8, 1);
      var marker = new Float64Array(0), speciesArgs, speciesReads = 0;
      floatView.constructor = { get [Symbol.species]() { speciesReads++; return function(){ speciesArgs = arguments; return marker; }; } };
      var detachEnd = {valueOf:function(){detachDuringEnd.transfer(); return 0;}};
      check(floatView.subarray(1, detachEnd) === marker && speciesReads === 1,
            'custom species still runs after end coercion detaches source');
      check(speciesArgs.length === 3 && speciesArgs[0] === detachDuringEnd && speciesArgs[1] === 16 && speciesArgs[2] === 0,
            'species receives captured buffer offset and clamped length');

      // An initially out-of-bounds fixed view also has sourceLength zero; its
      // start conversion and species construction remain observable.
      var oobBuffer = new ArrayBuffer(8, {maxByteLength:16}), fixedOob = new Uint8Array(oobBuffer, 4, 4);
      oobBuffer.resize(2);
      var oobArgs, oobMarker = new Uint8Array(0), oobOrder = '';
      fixedOob.constructor = { [Symbol.species]: function(){ oobArgs = arguments; return oobMarker; } };
      check(fixedOob.subarray({valueOf:function(){oobOrder += 'b'; return 0;}}) === oobMarker && oobOrder === 'b',
            'fixed out-of-bounds source uses zero captured length and still constructs species');
      check(oobArgs.length === 3 && oobArgs[0] === oobBuffer && oobArgs[1] === 4 && oobArgs[2] === 0,
            'out-of-bounds source preserves its internal byte offset');
      print('TypedArray.subarray ok');"#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.subarray ok\n"
    );
}
