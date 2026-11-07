use ferroscript::conformance::{self, Request};

fn run(source: &str, harness: &str) -> conformance::Outcome {
    let request = Request {
        source: source.into(),
        harness: harness.into(),
        strict: false,
        raw: false,
        module: false,
        path: String::new(),
    };
    match conformance::compile(&request).unwrap() {
        Ok(artifact) => conformance::execute(&artifact.wasm).unwrap(),
        Err(outcome) => outcome,
    }
}

#[test]
fn structured_errors_are_not_classified_from_names_or_messages() {
    let result = run(
        "var e = new TypeError('x'); e.name='RangeError'; throw e;",
        "",
    );
    assert_eq!(result.phase, "runtime");
    assert_eq!(result.error_type.as_deref(), Some("TypeError"));
    let result = run("throw {name:'TypeError',message:'TypeError'};", "");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type, None);
    let result = run("throw 'TypeError';", "");
    assert_eq!(result.error_type, None);
}

#[test]
fn test262_harness_error_type_is_classified_by_captured_prototype_identity() {
    let harness = "function Test262Error(message) { this.message = message || ''; }";
    let result = run(
        "var thrown = new Test262Error('expected'); Test262Error.name = 'TypeError'; Test262Error.prototype = {}; throw thrown;",
        harness,
    );
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type.as_deref(), Some("Test262Error"));

    let result = run("throw {name:'Test262Error',message:'spoofed'};", harness);
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type, None);
}

#[test]
fn thrown_messages_are_recorded_without_changing_classification_or_output() {
    let result = run("print('before'); throw new TypeError('plain message');", "");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type.as_deref(), Some("TypeError"));
    assert_eq!(result.message.as_deref(), Some("plain message"));
    assert_eq!(result.stdout, "before\n");

    // Reading the message runs guest code; its abrupt completion is contained.
    let result = run(
        "throw { get message() { throw new Error('getter'); } };",
        "",
    );
    assert_eq!((result.status.as_str(), result.error_type), ("throw", None));
    assert_eq!((result.message, result.stdout.as_str()), (None, ""));

    let result = run("throw 'text';", "");
    assert_eq!((result.status.as_str(), result.message), ("throw", None));

    let result = run("throw new Error('x'.repeat(5000));", "");
    assert_eq!(result.message.map(|message| message.len()), Some(1024));

    let result = run("print('ok');", "");
    assert_eq!((result.status.as_str(), result.message), ("pass", None));
}

#[test]
fn missing_test262_error_capture_does_not_match_null_prototype_thrown_values() {
    let result = run("throw Object.create(null);", "");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type, None);

    let request = Request {
        source: "throw Object.create(null);".into(),
        harness: String::new(),
        strict: false,
        raw: true,
        module: false,
        path: String::new(),
    };
    let result = match conformance::compile(&request).unwrap() {
        Ok(artifact) => conformance::execute(&artifact.wasm).unwrap(),
        Err(outcome) => outcome,
    };
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type, None);
}

#[test]
fn native_error_intrinsics_have_constructor_call_and_inheritance_semantics() {
    let result = run(
        concat!(
            "var calls=0; var input={toString:function(){calls++;return 'message';}}; ",
            "var receiver={}; var called=EvalError.call(receiver,input); ",
            "var constructed=new URIError(input); class SubError extends EvalError{} ",
            "var sub=new SubError(); var ep=Object.getOwnPropertyDescriptor(EvalError,'prototype'); ",
            "var mp=Object.getOwnPropertyDescriptor(called,'message'); ",
            "var np=Object.getOwnPropertyDescriptor(EvalError.prototype,'name'); ",
            "if(typeof EvalError!=='function'||typeof URIError!=='function'||EvalError.name!=='EvalError'||URIError.name!=='URIError'||EvalError.length!==1||URIError.length!==1)throw 1; ",
            "if(calls!==2||called===receiver||called.message!=='message'||constructed.message!=='message')throw 2; ",
            "if(Object.getPrototypeOf(EvalError)!==Error||Object.getPrototypeOf(URIError)!==Error||Object.getPrototypeOf(EvalError.prototype)!==Error.prototype||Object.getPrototypeOf(URIError.prototype)!==Error.prototype)throw 3; ",
            "if(Object.getPrototypeOf(called)!==EvalError.prototype||Object.getPrototypeOf(constructed)!==URIError.prototype||Object.getPrototypeOf(sub)!==SubError.prototype)throw 4; ",
            "if(ep.writable!==false||ep.enumerable!==false||ep.configurable!==false||mp.writable!==true||mp.enumerable!==false||mp.configurable!==true)throw 5; ",
            "if(np.value!=='EvalError'||np.writable!==true||np.enumerable!==false||np.configurable!==true)throw 6; ",
            "if(Object.prototype.hasOwnProperty.call(EvalError(), 'message')||Object.prototype.hasOwnProperty.call(URIError(undefined), 'message'))throw 7;",
        ),
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");

    let result = run(
        "try { EvalError(Symbol()); throw 0; } catch (error) { if (!(error instanceof TypeError)) throw 1; }",
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");

    let result = run(
        "var e=new EvalError('runtime'); e.name='URIError'; throw e;",
        "",
    );
    assert_eq!(result.error_type.as_deref(), Some("EvalError"));
    let result = run(
        "var e=URIError('runtime'); e.name='EvalError'; throw e;",
        "",
    );
    assert_eq!(result.error_type.as_deref(), Some("URIError"));
}

#[test]
fn aggregate_error_constructor_matches_error_shape_and_iteration_order() {
    let result = run(
        concat!(
            "var order=[], causeMarker={}; ",
            "var errors={}; errors[Symbol.iterator]=function(){order.push('iterator');var i=0;return {next:function(){return i<2?{value:i++,done:false}:{done:true};}};}; ",
            "var message={toString:function(){order.push('message');return 'aggregate';}}; ",
            "var options=Object.create({get cause(){order.push('cause');return causeMarker;}}); ",
            "var error=new AggregateError(errors,message,options); ",
            "var mp=Object.getOwnPropertyDescriptor(error,'message'), cp=Object.getOwnPropertyDescriptor(error,'cause'), ep=Object.getOwnPropertyDescriptor(error,'errors'); ",
            "var ap=Object.getOwnPropertyDescriptor(AggregateError,'prototype'), an=Object.getOwnPropertyDescriptor(AggregateError.prototype,'name'), am=Object.getOwnPropertyDescriptor(AggregateError.prototype,'message'), ac=Object.getOwnPropertyDescriptor(AggregateError.prototype,'constructor'); ",
            "if(typeof AggregateError!=='function'||AggregateError.name!=='AggregateError'||AggregateError.length!==2)throw 1; ",
            "if(Object.getPrototypeOf(AggregateError)!==Error||Object.getPrototypeOf(AggregateError.prototype)!==Error.prototype)throw 2; ",
            "if(ap.writable!==false||ap.enumerable!==false||ap.configurable!==false||an.value!=='AggregateError'||an.writable!==true||an.enumerable!==false||an.configurable!==true)throw 10; ",
            "if(am.value!==''||am.writable!==true||am.enumerable!==false||am.configurable!==true||ac.value!==AggregateError||ac.writable!==true||ac.enumerable!==false||ac.configurable!==true)throw 11; ",
            "if(error.name!=='AggregateError'||error.message!=='aggregate'||error.errors.length!==2||error.errors[0]!==0||error.errors[1]!==1)throw 3; ",
            "if(error.cause!==causeMarker||order.join(',')!=='message,cause,iterator')throw 4; ",
            "if(mp.writable!==true||mp.enumerable!==false||mp.configurable!==true||cp.writable!==true||cp.enumerable!==false||cp.configurable!==true)throw 5; ",
            "if(ep.value!==error.errors||ep.writable!==true||ep.enumerable!==false||ep.configurable!==true)throw 6; ",
            "var absent=new AggregateError([]); var explicitUndefined=new AggregateError([],undefined,{cause:undefined}); ",
            "if(Object.prototype.hasOwnProperty.call(absent,'message')||Object.prototype.hasOwnProperty.call(absent,'cause')||!Object.prototype.hasOwnProperty.call(explicitUndefined,'cause'))throw 7; ",
            "class SubAggregate extends AggregateError{} var sub=new SubAggregate([causeMarker]); ",
            "if(Object.getPrototypeOf(sub)!==SubAggregate.prototype||sub.errors[0]!==causeMarker)throw 8; ",
            "var receiver={}, called=AggregateError.call(receiver,[3]); ",
            "if(called===receiver||Object.getPrototypeOf(called)!==AggregateError.prototype||called.errors[0]!==3)throw 9; ",
            "var intrinsicPrototype=AggregateError.prototype; AggregateError.prototype=Object.create(intrinsicPrototype); ",
            "if(AggregateError.prototype!==intrinsicPrototype||Object.getPrototypeOf(AggregateError([]))!==intrinsicPrototype)throw 12;"
        ),
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");
}

#[test]
fn aggregate_error_abrupt_message_cause_and_iterator_completions_keep_order() {
    let result = run(
        concat!(
            "var marker={}, iteratorGets=0; ",
            "var iterable={}; iterable[Symbol.iterator]=function(){iteratorGets++;return {next:function(){return {done:true};}};}; ",
            "try { new AggregateError(iterable,{toString:function(){throw marker;}}); throw 1; } catch(e) { if(e!==marker)throw 2; } ",
            "if(iteratorGets!==0)throw 3; ",
            "try { new AggregateError(iterable,undefined,{get cause(){throw marker;}}); throw 4; } catch(e) { if(e!==marker)throw 5; } ",
            "if(iteratorGets!==0)throw 6; ",
            "var closes=0, nextThrows={}; var nextIterable={}; nextIterable[Symbol.iterator]=function(){return {next:function(){throw nextThrows;},return:function(){closes++;return {};}};}; ",
            "try { new AggregateError(nextIterable); throw 7; } catch(e) { if(e!==nextThrows)throw 8; } ",
            "if(closes!==0)throw 9; ",
            "var valueThrows={}, valueIterable={}; valueIterable[Symbol.iterator]=function(){return {next:function(){return {done:false,get value(){throw valueThrows;}};},return:function(){closes++;return {};}};}; ",
            "try { new AggregateError(valueIterable); throw 10; } catch(e) { if(e!==valueThrows)throw 11; } ",
            "if(closes!==0)throw 12;"
        ),
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");
}

#[test]
fn reflect_construct_uses_new_target_and_intrinsic_default_prototypes() {
    let result = run(
        concat!(
            "var own={tag:'newTarget'}; function NewTarget(){} NewTarget.prototype=own; ",
            "function Target(a){this.value=a;} var result=Reflect.construct(Target,[17],NewTarget); ",
            "if(result.value!==17||Object.getPrototypeOf(result)!==own)throw 1; ",
            "function PrimitiveProto(){} PrimitiveProto.prototype=1; ",
            "var ordinary=Reflect.construct(Target,[19],PrimitiveProto); ",
            "if(ordinary.value!==19||Object.getPrototypeOf(ordinary)!==Object.prototype)throw 2; ",
            "var array=Reflect.construct(Array,[2],PrimitiveProto); ",
            "if(!Array.isArray(array)||array.length!==2||Object.getPrototypeOf(array)!==Array.prototype)throw 3; ",
            "var custom=Reflect.construct(Array,[1,2],NewTarget); ",
            "if(custom.length!==2||custom[0]!==1||Object.getPrototypeOf(custom)!==own)throw 4; ",
            "var error=Reflect.construct(AggregateError,[[3],'x'],NewTarget); ",
            "if(error.message!=='x'||error.errors[0]!==3||Object.getPrototypeOf(error)!==own)throw 5; ",
            "var basicError=Reflect.construct(Error,['x'],PrimitiveProto); ",
            "if(basicError.message!=='x'||Object.getPrototypeOf(basicError)!==Error.prototype)throw 14; ",
            "var existing={kept:true}; var objectResult=Reflect.construct(Object,[existing],NewTarget); ",
            "if(objectResult===existing||objectResult.kept!==undefined||Object.getPrototypeOf(objectResult)!==own)throw 15; ",
            "var d=Object.getOwnPropertyDescriptor(Reflect,'construct'); ",
            "if(Reflect.construct.name!=='construct'||Reflect.construct.length!==2||d.enumerable!==false||d.writable!==true||d.configurable!==true)throw 6; ",
            "try{Reflect.construct(Target);throw 7;}catch(e){if(!(e instanceof TypeError))throw 8;} ",
            "try{Reflect.construct({},[],Target);throw 9;}catch(e){if(!(e instanceof TypeError))throw 10;} ",
            "try{Reflect.construct(Target,[],{});throw 11;}catch(e){if(!(e instanceof TypeError))throw 12;} ",
            "var reads=[]; var list={get length(){reads.push('length');return 1;},get 0(){reads.push('zero');return 4;}}; ",
            "var constructed=Reflect.construct(Target,list); if(constructed.value!==4||reads.join(',')!=='length,zero')throw 13; ",
            "var order=[], Bound=Target.bind(null), protoMarker={}, desiredPrototype={}; var throwPrototype=null; ",
            "Object.defineProperty(Function.prototype,'prototype',{configurable:true,get:function(){order.push('prototype');if(throwPrototype!==null)throw throwPrototype;return desiredPrototype;}}); ",
            "var orderedList={get length(){order.push('length');return 0;}}; Reflect.construct(Target,orderedList,Bound); ",
            "if(order.join(',')!=='length,prototype')throw 16; ",
            "order=[];throwPrototype=protoMarker; try{Reflect.construct(Array,[-1],Bound);throw 17;}catch(e){if(e!==protoMarker)throw 18;} ",
            "if(order.join(',')!=='prototype')throw 19; throwPrototype=null; ",
            "order=[];var emptyString=Reflect.construct(String,[],Bound); ",
            "if(order.join(',')!=='prototype'||Object.getPrototypeOf(emptyString)!==desiredPrototype||String.prototype.valueOf.call(emptyString)!=='')throw 20; ",
            "order=[];var numberInput={valueOf:function(){order.push('convert');return 5;}}; ",
            "var numberWrapper=Reflect.construct(Number,[numberInput],Bound); ",
            "if(order.join(',')!=='convert,prototype'||Object.getPrototypeOf(numberWrapper)!==desiredPrototype)throw 21; ",
            "order=[];var stringInput={toString:function(){order.push('convert');return 's';}}; ",
            "var stringWrapper=Reflect.construct(String,[stringInput],Bound); ",
            "if(order.join(',')!=='convert,prototype'||Object.getPrototypeOf(stringWrapper)!==desiredPrototype)throw 22; ",
            "order=[];try{Reflect.construct(Promise,[null],Bound);throw 23;}catch(e){if(!(e instanceof TypeError))throw 24;} ",
            "if(order.length!==0)throw 25; try{Promise();throw 26;}catch(e){if(!(e instanceof TypeError))throw 27;} ",
            "order=[];var promise=Reflect.construct(Promise,[function(resolve){order.push('executor');resolve(1);}],Bound); ",
            "if(order.join(',')!=='prototype,executor'||Object.getPrototypeOf(promise)!==desiredPrototype)throw 28; ",
            "var outerExecutor=function(){order.push('outer-executor');}; var innerExecutor=function(){order.push('inner-executor');}; ",
            "var innerBoundPromise=Promise.bind(null,innerExecutor), outerBoundPromise=innerBoundPromise.bind(null,outerExecutor); ",
            "order=[];var boundPromise=Reflect.construct(outerBoundPromise,[null],Bound); ",
            "if(order.join(',')!=='prototype,inner-executor'||Object.getPrototypeOf(boundPromise)!==desiredPrototype)throw 29; ",
            "var validInner=Promise.bind(null,innerExecutor), invalidOuter=validInner.bind(null,null); order=[]; ",
            "var innerWins=Reflect.construct(invalidOuter,[outerExecutor],Bound); ",
            "if(order.join(',')!=='prototype,inner-executor'||Object.getPrototypeOf(innerWins)!==desiredPrototype)throw 30; ",
            "var invalidInner=Promise.bind(null,null), validOuter=invalidInner.bind(null,outerExecutor); order=[]; ",
            "try{Reflect.construct(validOuter,[outerExecutor],Bound);throw 31;}catch(e){if(!(e instanceof TypeError))throw 32;} ",
            "if(order.length!==0)throw 36; ",
            "class SubPromise extends Promise{} var subclass=new SubPromise(function(){}); ",
            "if(!(subclass instanceof Promise)||!(subclass instanceof SubPromise))throw 33; ",
            "var capability=Promise.withResolvers(); if(!(capability.promise instanceof Promise))throw 34; ",
            "async function asyncPromise(){return 1;} var asyncResult=asyncPromise(); if(!(asyncResult instanceof Promise))throw 35;"
        ),
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");
}

#[test]
fn structured_phases_distinguish_user_syntax_harness_and_execution() {
    let result = run("var = ;", "");
    assert_eq!(
        (result.phase.as_str(), result.error_type.as_deref()),
        ("parse", Some("SyntaxError"))
    );
    let result = run(
        "print('must not execute');",
        "throw new TypeError('harness');",
    );
    assert_eq!(result.phase, "harness");
    assert_eq!(result.stdout, "");
    let result = run("throw new SyntaxError('runtime');", "");
    assert_eq!(result.phase, "runtime");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn raw_syntax_errors_are_observed_without_prefixes() {
    let request = Request {
        source: "#! /bin/js\r\nvar = ;".into(),
        harness: String::new(),
        strict: false,
        raw: true,
        module: false,
        path: String::new(),
    };
    let result = conformance::compile(&request).unwrap().err().unwrap();
    assert_eq!(result.phase, "parse");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn invalid_generated_wasm_is_reported_as_a_compiler_error() {
    // The Wasm is syntactically valid but its function cannot satisfy the
    // declared return type, matching invalid output from the JS compiler.
    let wasm = wat::parse_str("(module (func (result i32)))").unwrap();
    let outcome = conformance::execute(&wasm).unwrap();
    assert_eq!(
        (outcome.phase.as_str(), outcome.status.as_str()),
        ("compile", "error")
    );
    assert_eq!(outcome.error_type, None);
    assert!(outcome.diagnostic.is_some());
}

#[test]
fn restricted_global_property_rejects_lexical_declaration() {
    let result = run("let undefined;", "");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn global_lexical_declaration_rejects_an_existing_var_binding() {
    let result = run("let existingVar;", "var existingVar = 1;");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn global_lexical_binding_respects_existing_property_attributes() {
    let configurable = run(
        "let sharedName = 6; if (sharedName !== 6 || globalThis.sharedName !== 5) throw 0;",
        "Object.defineProperty(globalThis, 'sharedName', {value: 5, configurable: true});",
    );
    assert_eq!(configurable.status, "pass");
    let restricted = run(
        "let restrictedName;",
        "Object.defineProperty(globalThis, 'restrictedName', {value: 1});",
    );
    assert_eq!(restricted.status, "throw");
    assert_eq!(restricted.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn bare_global_var_does_not_set_an_existing_accessor() {
    let result = run(
        "var existingAccessor; if (existingAccessor !== 42 || calls !== 0) throw 0;",
        "var calls=0; Object.defineProperty(globalThis, 'existingAccessor', {configurable:true, get:function(){return 42;}, set:function(){calls++;}});",
    );
    assert_eq!(result.status, "pass", "{result:?}");
}

#[test]
fn bootstrap_detaching_an_array_buffer_twice_is_a_noop() {
    let bootstrap = include_str!("../scripts/test262-bootstrap.js");
    let result = run(
        r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        var buffer = new ArrayBuffer(8);
        $262.detachArrayBuffer(buffer);
        check(buffer.detached && buffer.byteLength === 0, 'detached');
        $262.detachArrayBuffer(buffer);
        check(buffer.detached, 'detaching again is a no-op');
        var threw = false;
        try { $262.detachArrayBuffer(new ArrayBuffer(1), 'key'); } catch (error) { threw = error instanceof TypeError; }
        check(threw, 'detach keys stay unsupported');
        "#,
        bootstrap,
    );
    assert_eq!(
        (result.status.as_str(), result.message.as_deref()),
        ("pass", None),
        "{result:?}"
    );
}

#[test]
fn html_dda_object_is_only_in_structured_modules_and_follows_annex_b() {
    let source = r#"
        var dda = __fs_test262_html_dda;
        function check(condition, message) { if (!condition) throw new Error(message); }
        check(typeof dda === 'undefined' && typeof dda !== 'object' && typeof dda !== 'function', 'typeof');
        check(!dda && !Boolean(dda) && (dda ? false : true) && !(dda && true), 'ToBoolean');
        check(dda == null && dda == undefined && null == dda && undefined == dda, 'loose nullish equality');
        check(!(dda != null) && !(undefined != dda) && dda == dda, 'loose inequality');
        check(dda != 0 && dda != '' && dda != false && dda != 'undefined' && dda != {}, 'other loose operands');
        check(dda !== null && dda !== undefined && dda === dda, 'strict equality');
        check((dda ?? 1) === dda && dda?.x === undefined, 'not nullish');
        check(dda() === null && dda('') === null && dda(undefined) === undefined, 'call results');
        var constructed = false;
        try { new dda(); constructed = true; } catch (error) { check(error instanceof TypeError, 'new TypeError'); }
        check(!constructed, 'not a constructor');
        dda.x = 1;
        check(dda.x === 1 && Object.getOwnPropertyDescriptor(dda, 'prototype') === undefined, 'ordinary properties');
        var bound = Function.prototype.bind.call(dda);
        check(typeof bound === 'function' && bound() === null && !!bound && bound != null, 'a bound function is ordinary');
        check(typeof function() {} === 'function' && !!function() {} && function() {} != null, 'functions unchanged');
        check(typeof (() => {}) === 'function' && !!(() => {}) && (() => {}) != null, 'arrow functions unchanged');
        check(typeof {} === 'object' && !!{} && {} != null && typeof Math.max === 'function', 'objects unchanged');
        check(Object.getOwnPropertyNames(globalThis).indexOf('__fs_test262_html_dda') < 0, 'not a global property');
    "#;
    let result = run(source, "");
    assert_eq!(
        (result.status.as_str(), result.message.as_deref()),
        ("pass", None),
        "{result:?}"
    );

    // Ordinary modules have no way to name or create such an object.
    let artifact = ferroscript::compile_javascript(
        "if (typeof __fs_test262_html_dda !== 'undefined') throw new Error('leaked');",
    )
    .unwrap();
    ferroscript::execute_javascript(&artifact.wasm).unwrap();
}

#[test]
fn bootstrap_exposes_the_html_dda_object_as_a_host_hook() {
    let bootstrap = include_str!("../scripts/test262-bootstrap.js");
    let result = run(
        r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        var dda = $262.IsHTMLDDA;
        check(typeof dda === 'undefined' && dda !== undefined && !dda && dda == null, 'host object');
        check(dda() === null && dda('') === null, 'call');
        "#,
        bootstrap,
    );
    assert_eq!(
        (result.status.as_str(), result.message.as_deref()),
        ("pass", None),
        "{result:?}"
    );
}
