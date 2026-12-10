use offscript::{compile_javascript, execute_javascript};

#[test]
fn arraybuffer_transfer_detaches_and_invalidates_views() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('ArrayBuffer detach: ' + message); }
      function throwsTypeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      var getter = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'detached');
      check(getter && !getter.enumerable && getter.configurable && getter.get.length === 0, 'detached getter metadata');
      var buffer = new ArrayBuffer(4, {maxByteLength: 8});
      var bytes = new Uint8Array(buffer); bytes.set([7, 8, 9, 10]);
      var fixed = new Uint16Array(buffer, 0, 2), view = new DataView(buffer);
      var moved = buffer.transfer(6);
      check(buffer.detached && buffer.byteLength === 0 && buffer.maxByteLength === 0 && buffer.resizable,
            'source detached getters');
      check(moved.byteLength === 6 && moved.maxByteLength === 8 && moved.resizable, 'transfer preserves resizability');
      check(new Uint8Array(moved)[0] === 7 && new Uint8Array(moved)[3] === 10 && new Uint8Array(moved)[4] === 0,
            'transfer copies and zero fills');
      check(bytes.length === 0 && bytes.byteLength === 0 && bytes.byteOffset === 0 && bytes.buffer === buffer,
            'typed array view after detach');
      check(bytes[0] === undefined && fixed[0] === undefined && ArrayBuffer.isView(bytes), 'detached indexed access');
      bytes[0] = 55;
      check(bytes[0] === undefined, 'detached indexed writes are ignored');
      check(throwsTypeError(function(){ bytes.reverse(); }), 'typed array methods validate detached buffers');
      check(throwsTypeError(function(){ view.getUint8(0); }), 'DataView reads reject detached buffers');
      check(throwsTypeError(function(){ return view.byteLength; }), 'DataView byteLength rejects detached buffers');
      check(view.buffer === buffer, 'DataView buffer getter remains available');
      check(throwsTypeError(function(){ new Uint8Array(buffer); }), 'typed array construction rejects detached buffers');
      check(throwsTypeError(function(){ new DataView(buffer); }), 'DataView construction rejects detached buffers');
      check(throwsTypeError(function(){ buffer.transfer(); }), 'a detached buffer cannot be transferred again');
      check(throwsTypeError(function(){ buffer.resize(0); }), 'detached buffer cannot be resized');
      var fixedResize = new ArrayBuffer(1), fixedCoercionRan = false;
      check(throwsTypeError(function(){ fixedResize.resize({valueOf:function(){fixedCoercionRan=true;return 0;}}); }) && !fixedCoercionRan,
            'fixed ArrayBuffer rejects resize before ToIndex');
      var detachedResizable = new ArrayBuffer(1, {maxByteLength: 2});
      detachedResizable.transfer();
      var detachedCoercionRan = false;
      check(throwsTypeError(function(){ detachedResizable.resize({valueOf:function(){detachedCoercionRan=true;return 1;}}); }) && detachedCoercionRan,
            'detached resizable ArrayBuffer checks detachment after ToIndex');

      var capturedDetach = (function(transfer, apply) {
        return function(buffer) { apply(transfer, buffer, [0]); };
      })(ArrayBuffer.prototype.transfer, Reflect.apply);
      var originalTransfer = ArrayBuffer.prototype.transfer;
      ArrayBuffer.prototype.transfer = function(){ throw new Error('patched prototype transfer'); };
      var overridden = new ArrayBuffer(1);
      overridden.transfer = function(){ throw new Error('patched own transfer'); };
      capturedDetach(overridden);
      check(overridden.detached, 'captured host detach ignores own and prototype transfer overrides');
      ArrayBuffer.prototype.transfer = originalTransfer;

      var resizable = new ArrayBuffer(3, {maxByteLength: 7});
      new Uint8Array(resizable).set([1, 2, 3]);
      var overLimit = false;
      try { resizable.transfer(8); } catch (e) { overLimit = e instanceof RangeError; }
      check(overLimit && !resizable.detached && resizable.byteLength === 3,
            'failed transfer leaves source attached');
      var fixedCopy = resizable.transferToFixedLength(2);
      check(resizable.detached && fixedCopy.byteLength === 2 && fixedCopy.maxByteLength === 2 && !fixedCopy.resizable,
            'transferToFixedLength produces a fixed buffer');
      check(new Uint8Array(fixedCopy)[0] === 1 && new Uint8Array(fixedCopy)[1] === 2,
            'fixed transfer truncates the copied bytes');

      var reentrant = new ArrayBuffer(2);
      var outerThrew = false;
      try { reentrant.transfer({valueOf:function(){ reentrant.transfer(); return 1; }}); }
      catch (e) { outerThrew = e instanceof TypeError; }
      check(outerThrew && reentrant.detached, 'transfer rechecks after ToIndex user code');
      var constructorBuffer = new ArrayBuffer(2);
      var constructorThrew = false;
      try { new Uint8Array(constructorBuffer, {valueOf:function(){ constructorBuffer.transfer(); return 0; }}); }
      catch (e) { constructorThrew = e instanceof TypeError; }
      check(constructorThrew && constructorBuffer.detached, 'typed array constructor rechecks after offset coercion');
      var dataViewBuffer = new ArrayBuffer(1), dataView = new DataView(dataViewBuffer), dataViewThrew = false;
      try { dataView.getUint8({valueOf:function(){ dataViewBuffer.transfer(); return 0; }}); }
      catch (e) { dataViewThrew = e instanceof TypeError; }
      check(dataViewThrew && dataViewBuffer.detached, 'DataView access rechecks after index coercion');
      var setterBuffer = new ArrayBuffer(1), setterView = new DataView(setterBuffer), setterThrew = false;
      try { setterView.setUint8(0, {valueOf:function(){ setterBuffer.transfer(); return 5; }}); }
      catch (e) { setterThrew = e instanceof TypeError; }
      check(setterThrew && setterBuffer.detached, 'DataView write rechecks after value coercion');
      var withBuffer = new ArrayBuffer(1), withView = new Uint8Array(withBuffer), withOrder = '', withRange = false;
      try { withView.with(0, {valueOf:function(){ withOrder += 'v'; withBuffer.transfer(); return 5; }}); }
      catch (e) { withRange = e instanceof RangeError; }
      check(withRange && withOrder === 'v' && withBuffer.detached, 'TypedArray.with converts replacement before detached index validation');
      var fillBuffer = new ArrayBuffer(1), fillView = new Uint8Array(fillBuffer), fillThrew = false;
      try { fillView.fill({valueOf:function(){ fillBuffer.transfer(); return 5; }}); }
      catch (e) { fillThrew = e instanceof TypeError; }
      check(fillThrew && fillBuffer.detached, 'TypedArray.fill revalidates after value coercion');
      var setBuffer = new ArrayBuffer(1), setView = new Uint8Array(setBuffer), setSource = {};
      Object.defineProperty(setSource, '0', {get:function(){ setBuffer.transfer(); return 5; }});
      setSource.length = 1;
      setView.set(setSource);
      check(setBuffer.detached && setView[0] === undefined, 'TypedArray.set ignores element writes after getter detaches target');
      print('ArrayBuffer detachment ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(&source).unwrap().wasm).unwrap(),
        "ArrayBuffer detachment ok\n"
    );
}

#[test]
fn test262_detach_hook_uses_captured_transfer_and_apply_intrinsics() {
    let source = [
        include_str!("../../scripts/test262-bootstrap.js"),
        r#"
          function check(ok, message) { if (!ok) throw new Error('Test262 detach hook: ' + message); }
          var originalTransfer = ArrayBuffer.prototype.transfer;
          var originalApply = Reflect.apply;
          ArrayBuffer.prototype.transfer = function(){ throw new Error('patched prototype transfer'); };
          Reflect.apply = function(){ throw new Error('patched Reflect.apply'); };
          var buffer = new ArrayBuffer(2);
          buffer.transfer = function(){ throw new Error('patched own transfer'); };
          $262.detachArrayBuffer(buffer);
          check(buffer.detached && buffer.byteLength === 0,
                'host detach is independent of overridable properties');
          ArrayBuffer.prototype.transfer = originalTransfer;
          Reflect.apply = originalApply;
          print('Test262 detach hook ok');
        "#,
    ]
    .concat();
    assert_eq!(
        execute_javascript(&compile_javascript(&source).unwrap().wasm).unwrap(),
        "Test262 detach hook ok\n"
    );
}
