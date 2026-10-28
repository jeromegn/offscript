use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn suppressed_error_constructor_matches_error_brand_and_new_target_fallback() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error("SuppressedError: " + message); }
      var constructorDescriptor = Object.getOwnPropertyDescriptor(SuppressedError, "prototype");
      var globalDescriptor = Object.getOwnPropertyDescriptor(globalThis, "SuppressedError");
      var prototypeName = Object.getOwnPropertyDescriptor(SuppressedError.prototype, "name");
      var prototypeMessage = Object.getOwnPropertyDescriptor(SuppressedError.prototype, "message");
      var prototypeConstructor = Object.getOwnPropertyDescriptor(SuppressedError.prototype, "constructor");
      var nameDescriptor = Object.getOwnPropertyDescriptor(SuppressedError, "name");
      var lengthDescriptor = Object.getOwnPropertyDescriptor(SuppressedError, "length");
      check(typeof SuppressedError === "function" && SuppressedError.name === "SuppressedError" &&
        SuppressedError.length === 3, "constructor metadata");
      check(globalDescriptor.value === SuppressedError && globalDescriptor.writable &&
        !globalDescriptor.enumerable && globalDescriptor.configurable, "global property descriptor");
      check(Object.getPrototypeOf(SuppressedError) === Error &&
        Object.getPrototypeOf(SuppressedError.prototype) === Error.prototype, "prototype inheritance");
      check(!constructorDescriptor.writable && !constructorDescriptor.enumerable && !constructorDescriptor.configurable &&
        prototypeName.value === "SuppressedError" && prototypeName.writable && !prototypeName.enumerable && prototypeName.configurable &&
        prototypeMessage.value === "" && prototypeMessage.writable && !prototypeMessage.enumerable && prototypeMessage.configurable &&
        prototypeConstructor.value === SuppressedError && prototypeConstructor.writable &&
        !prototypeConstructor.enumerable && prototypeConstructor.configurable, "prototype descriptors");
      check(nameDescriptor.value === "SuppressedError" && !nameDescriptor.writable &&
        !nameDescriptor.enumerable && nameDescriptor.configurable && lengthDescriptor.value === 3 &&
        !lengthDescriptor.writable && !lengthDescriptor.enumerable && lengthDescriptor.configurable,
        "function descriptors");

      var errorValue = {}, suppressedValue = {};
      var instance = new SuppressedError(errorValue, suppressedValue, "message");
      var errorDescriptor = Object.getOwnPropertyDescriptor(instance, "error");
      var suppressedDescriptor = Object.getOwnPropertyDescriptor(instance, "suppressed");
      var messageDescriptor = Object.getOwnPropertyDescriptor(instance, "message");
      check(instance instanceof SuppressedError && instance instanceof Error && Error.isError(instance), "Error brand");
      check(instance.error === errorValue && instance.suppressed === suppressedValue && instance.message === "message",
        "argument order and message");
      check(errorDescriptor.value === errorValue && errorDescriptor.writable && !errorDescriptor.enumerable && errorDescriptor.configurable &&
        suppressedDescriptor.value === suppressedValue && suppressedDescriptor.writable && !suppressedDescriptor.enumerable && suppressedDescriptor.configurable &&
        messageDescriptor.value === "message" && messageDescriptor.writable && !messageDescriptor.enumerable && messageDescriptor.configurable,
        "instance descriptors");
      var optionsReads = 0;
      var options = { get cause() { optionsReads++; return errorValue; } };
      var ignoredOptions = new SuppressedError(1, 2, undefined, options);
      check(optionsReads === 0 && !Object.prototype.hasOwnProperty.call(ignoredOptions, "cause"), "no options handling");

      class SubSuppressedError extends SuppressedError {}
      var subclass = new SubSuppressedError(3, 4);
      check(subclass instanceof SubSuppressedError && subclass instanceof Error &&
        Object.getPrototypeOf(subclass) === SubSuppressedError.prototype && Error.isError(subclass), "subclass brand");
      var called = SuppressedError.call({}, 5, 6);
      check(called !== undefined && Object.getPrototypeOf(called) === SuppressedError.prototype &&
        called.error === 5 && called.suppressed === 6 && Error.isError(called), "call behavior");

      var values = [undefined, null, 42, false, true, Symbol(), "string"];
      var NewTarget = function () {};
      for (var i = 0; i < values.length; i++) {
        NewTarget.prototype = values[i];
        var result = Reflect.construct(SuppressedError, [], NewTarget);
        check(Object.getPrototypeOf(result) === SuppressedError.prototype, "primitive newTarget prototype fallback " + i);
      }
      print("SuppressedError ok");
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "SuppressedError ok\n"
    );
}

#[test]
#[ignore = "Proxy constructor interception is not supported in the guest runtime yet"]
fn suppressed_error_new_target_proxy_prototype_is_read_once_before_arguments() {
    let source = r#"
      var values = [undefined, null, 42, false, true, Symbol(), "string", SuppressedError.prototype];
      var reads = 0;
      var NewTarget = function () {};
      var proxy = new Proxy(NewTarget, { get: function (target, key) {
        if (key === "prototype") { reads++; return values[reads - 1]; }
        return target[key];
      } });
      for (var i = 0; i < values.length; i++) {
        var result = Reflect.construct(SuppressedError, [], proxy);
        if (Object.getPrototypeOf(result) !== SuppressedError.prototype || reads !== i + 1) throw new Error("prototype fallback/read count");
      }
      var thrown = {};
      var abruptProxy = new Proxy(NewTarget, { get: function (target, key) {
        if (key === "prototype") throw thrown;
        return target[key];
      } });
      try { Reflect.construct(SuppressedError, [], abruptProxy); throw new Error("expected getter throw"); }
      catch (error) { if (error !== thrown) throw error; }
      var order = "";
      var orderedProxy = new Proxy(NewTarget, { get: function (target, key) {
        if (key === "prototype") { order += "prototype,"; return SuppressedError.prototype; }
        return target[key];
      } });
      var message = { toString: function () { order += "message,"; return "ordered"; } };
      Reflect.construct(SuppressedError, [1, 2, message], orderedProxy);
      if (order !== "prototype,message,") throw new Error("prototype read order");
      print("SuppressedError Proxy newTarget ok");
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "SuppressedError Proxy newTarget ok\n"
    );
}
