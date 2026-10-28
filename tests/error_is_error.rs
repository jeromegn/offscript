use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn error_is_error_uses_internal_error_brand_without_observable_lookups() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error("Error.isError: " + message); }
      var method = Error.isError;
      var descriptor = Object.getOwnPropertyDescriptor(Error, "isError");
      check(typeof method === "function" && method.name === "isError" && method.length === 1 &&
        descriptor.writable && descriptor.configurable && !descriptor.enumerable, "intrinsic metadata");
      check(method() === false && method(null) === false && method(undefined) === false &&
        method(1) === false && method("x") === false && method(Symbol()) === false && method(1n) === false,
        "primitives are not errors");

      var constructors = [Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError];
      for (var i = 0; i < constructors.length; i++) {
        var error = new constructors[i]("x");
        check(method(error) === true, "NativeError brand " + constructors[i].name);
        Object.setPrototypeOf(error, {});
        check(method(error) === true, "brand survives prototype mutation");
      }
      check(method(new AggregateError([], "x")) === true, "AggregateError brand");
      class SubError extends TypeError {}
      check(method(new SubError("x")) === true, "subclass brand");
      var customNewTarget = function Custom() {};
      customNewTarget.prototype = {};
      check(method(Reflect.construct(Error, ["x"], customNewTarget)) === true, "newTarget brand");
      var fakeError = Object.create(Error.prototype);
      check(method(fakeError) === false && method(Error.prototype) === false,
        "prototype resemblance does not create a brand");
      var branded = new TypeError("brand");
      check(Object.prototype.toString.call(branded) === "[object Error]", "built-in Error tag");
      Object.setPrototypeOf(branded, {});
      check(Object.prototype.toString.call(branded) === "[object Error]", "built-in tag follows brand after prototype change");
      branded[Symbol.toStringTag] = "Custom";
      check(Object.prototype.toString.call(branded) === "[object Custom]", "Symbol.toStringTag overrides built-in tag");
      check(Object.prototype.toString.call(fakeError) === "[object Object]" &&
        Object.prototype.toString.call({}) === "[object Object]", "unbranded objects retain Object tag");

      var wrapperValueOf = [Symbol.prototype.valueOf, String.prototype.valueOf,
        Number.prototype.valueOf, Boolean.prototype.valueOf, BigInt.prototype.valueOf];
      for (var j = 0; j < wrapperValueOf.length; j++) {
        var rejectedWrapperReceiver = false;
        try { wrapperValueOf[j].call(branded); }
        catch (error) { rejectedWrapperReceiver = error instanceof TypeError && method(error); }
        check(rejectedWrapperReceiver, "ErrorData does not leak as a primitive wrapper value");
      }

      var marker = {};
      var conversion = 0;
      var candidate = {
        [Symbol.toPrimitive]: function () { conversion++; throw marker; },
        valueOf: function () { conversion++; throw marker; },
        toString: function () { conversion++; throw marker; }
      };
      check(method(candidate) === false && conversion === 0, "argument is not coerced");

      var messageTrace = "";
      var coercedMessage = new Error({ [Symbol.toPrimitive]: function (hint) {
        messageTrace += hint;
        return "message";
      } });
      check(method(coercedMessage) && coercedMessage.message === "message" && messageTrace === "string",
        "constructor message conversion remains ordered and branded");
      var thrownMessage = {};
      try { new Error({ toString: function () { throw thrownMessage; } }); }
      catch (error) { check(error === thrownMessage && !method(error), "abrupt message conversion preserves thrown identity"); }
      try { new Error(Symbol("message")); }
      catch (error) { check(method(error) && error instanceof TypeError, "symbol message conversion creates branded TypeError"); }

      var internallyCreated;
      try { [].push.apply(null, [1]); } catch (error) { internallyCreated = error; }
      check(method(internallyCreated) === true, "runtime-created error brand");
      print("Error.isError ok");
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Error.isError ok\n"
    );
}
