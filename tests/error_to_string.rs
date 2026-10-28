use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn error_to_string_respects_receiver_conversion_order_and_metadata() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var method = Error.prototype.toString;
      var descriptor = Object.getOwnPropertyDescriptor(Error.prototype, "toString");
      check(method.name === "toString" && method.length === 0 &&
        descriptor.writable && descriptor.configurable && !descriptor.enumerable &&
        !Object.prototype.hasOwnProperty.call(method, "prototype"), "metadata");
      var rejected = false; try { new method(); } catch (e) { rejected = e instanceof TypeError; }
      check(rejected, "not constructible");
      for (var receiver of [undefined, null, 0, true, "x", Symbol(), 1n]) {
        var threw = false; try { method.call(receiver); } catch (e) { threw = e instanceof TypeError; }
        check(threw, "primitive receiver");
      }
      check(method.call({}) === "Error", "defaults");
      check(method.call({name:"", message:"hello"}) === "hello", "empty name");
      check(method.call({name:"X", message:""}) === "X", "empty message");
      check(method.call({name:null, message:null}) === "null: null", "null values convert");
      check(method.call({name:undefined, message:undefined}) === "Error", "undefined defaults");
      check(new TypeError("bad").toString() === "TypeError: bad", "error prototype inheritance");
      var trace = "";
      var obj = { get name() { trace += "N"; return { toString:function(){ trace += "n"; return "name"; } }; },
                  get message() { trace += "M"; return { toString:function(){ trace += "m"; return "message"; } }; } };
      check(method.call(obj) === "name: message" && trace === "NnMm", "ordered getters and conversion");
      var marker = {}, touched = false;
      try { method.call({ get name(){ throw marker; }, get message(){ touched=true; } }); } catch (e) { check(e === marker, "abrupt identity"); }
      check(!touched, "message not observed after name throw");
      var text = method.call({name: "\uD83D\uDE00", message: "\uD834"});
      check(text.length === 5 && text.charCodeAt(0) === 0xd83d && text.charCodeAt(4) === 0xd834, "UTF-16 code units");
      print("Error.toString ok");
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Error.toString ok\n");
}
