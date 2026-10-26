use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn bare_var_declarations_preserve_existing_global_values() {
    let source = r#"
      var Object; var Infinity; var NaN; var undefined;
      function check(ok){if(!ok)throw new Error('bare var declaration');}
      check(typeof Object==='function' && Infinity===globalThis.Infinity);
      check(NaN!==NaN && undefined===globalThis.undefined);
      function parameter(x){var x; return x;}
      check(parameter(7)===7);
      print('bare var bindings ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "bare var bindings ok\n");
}

#[test]
fn global_lexicals_shadow_configurable_intrinsic_properties() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('global lexical');}
      let Array;
      check(Array===undefined && typeof globalThis.Array==='function');
      Array=12; check(Array===12 && typeof globalThis.Array==='function');
      let Object=9;
      check(Object===9 && typeof globalThis.Object==='function');
      globalThis.Array=17; check(Array===12 && globalThis.Array===17);
      class GlobalClass {} GlobalClass=4;
      function localClass(){class LocalClass {} LocalClass=5; return LocalClass;}
      check(GlobalClass===4 && localClass()===5 && !globalThis.hasOwnProperty('GlobalClass'));
      print('global lexical shadowing ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "global lexical shadowing ok\n");
}

#[test]
fn intrinsic_globals_are_object_bindings_and_errors_keep_intrinsic_identity() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('intrinsic global');}
      var originalObject=Object, originalTypeError=TypeError, originalNaN=isNaN;
      var d=Object.getOwnPropertyDescriptor(globalThis,'Object');
      check(d.value===Object && d.writable && !d.enumerable && d.configurable);
      d=Object.getOwnPropertyDescriptor(globalThis,'undefined');
      check(d.value===undefined && !d.writable && !d.enumerable && !d.configurable);
      check(globalThis.NaN!==globalThis.NaN && globalThis.Infinity===Infinity);
      function shadow(undefined,NaN){return undefined===4 && NaN===5;}
      check(shadow(4,5));
      globalThis.Object=17; check(Object===17); globalThis.Object=originalObject;
      var intrinsicPrototype=originalTypeError.prototype;
      originalTypeError.prototype={};
      globalThis.TypeError=17;
      var caught=false;
      try { Object.defineProperty(0,'x',{}); } catch(e) { caught=Object.getPrototypeOf(e)===intrinsicPrototype; }
      check(caught);
      originalTypeError.prototype=intrinsicPrototype;
      globalThis.TypeError=originalTypeError;
      var originalReferenceError=ReferenceError; globalThis.ReferenceError=17; caught=false;
      try { missingGlobalForErrorIdentity; } catch(e) { caught=e instanceof originalReferenceError; }
      check(caught); globalThis.ReferenceError=originalReferenceError;
      function overwriteInfinity(){'use strict'; Infinity=0;}
      caught=false; try { overwriteInfinity(); } catch(e) { caught=e instanceof originalTypeError; }
      check(caught && Infinity===globalThis.Infinity);
      delete globalThis.isNaN; check(typeof isNaN==='undefined');
      globalThis.isNaN=originalNaN; check(isNaN('x'));
      print('intrinsic globals ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "intrinsic globals ok\n");
}

#[test]
fn global_var_bindings_and_object_properties_share_values() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('global object binding');}
      var topLevel=1; let lexicalOnly=12;
      check(globalThis.topLevel===1 && globalThis.hasOwnProperty('topLevel'));
      check(!globalThis.hasOwnProperty('lexicalOnly'));
      globalThis.lexicalOnly=77; delete globalThis.lexicalOnly; check(lexicalOnly===12);
      topLevel=2; check(globalThis.topLevel===2);
      globalThis.topLevel=3; check(topLevel===3);
      var d=Object.getOwnPropertyDescriptor(globalThis,'topLevel');
      check(d.writable && d.enumerable && !d.configurable);
      function local(){var localOnly=4;return localOnly;}
      check(local()===4 && !globalThis.hasOwnProperty('localOnly'));
      globalThis.dynamicBinding=5; check(dynamicBinding===5);
      function update(){'use strict';dynamicBinding=6;}
      update(); check(globalThis.dynamicBinding===6);
      delete globalThis.dynamicBinding; check(typeof dynamicBinding==='undefined');
      var stored=0;
      Object.defineProperty(globalThis,'accessorBinding',{configurable:true,
        get:function(){return stored;},set:function(v){stored=v;}});
      accessorBinding=9; check(accessorBinding===9 && stored===9);
      print('global object bindings ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "global object bindings ok\n");
}

#[test]
fn literal_accessors_shadow_inherited_and_replace_own_data_properties() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('literal accessor');}
      var calls=0, object={
        get toString(){return 'own';},
        get valueOf(){return 7;},
        x:1, get x(){return calls;}, set x(v){calls=v;}
      };
      check(object.toString==='own' && object.valueOf===7);
      object.x=9; check(object.x===9);
      var d=Object.getOwnPropertyDescriptor(object,'x');
      check(typeof d.get==='function' && typeof d.set==='function' && d.enumerable && d.configurable);
      var name='toString', dynamic={get [name](){return 'dynamic';}};
      check(dynamic.toString==='dynamic');
      print('literal accessors ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "literal accessors ok\n");
}

#[test]
fn has_own_property_coerces_keys_and_rejects_null_receivers() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('hasOwnProperty');}
      var f=Object.prototype.hasOwnProperty, key=Symbol(), object={}; object[key]=1;
      var calls=0, converted={};
      converted[Symbol.toPrimitive]=function(hint){calls++;check(hint==='string');return key;};
      check(f.call(object,converted) && calls===1);
      check(!f.call(4,'missing'));
      try { f.call(null,converted); throw new Error('expected TypeError'); } catch(e) { check(e instanceof TypeError); }
      check(calls===2 && f.length===1 && f.name==='hasOwnProperty');
      var sentinel={}, badKey={toString:function(){throw sentinel;}};
      try { f.call(null,badKey); throw new Error('expected key error'); } catch(e) { check(e===sentinel); }
      try { Object.prototype.propertyIsEnumerable.call(null,badKey); throw new Error('expected key error'); } catch(e) { check(e===sentinel); }
      try { new f(); throw new Error('expected TypeError'); } catch(e) { check(e instanceof TypeError); }
      print('hasOwnProperty ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "hasOwnProperty ok\n");
}

#[test]
fn property_is_enumerable_checks_own_string_and_symbol_descriptors() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('enumerability');}
      var symbol=Symbol(), parent={inherited:1}, object=Object.create(parent);
      object.visible=1; object[symbol]=2;
      Object.defineProperty(object,'hidden',{value:3});
      var f=Object.prototype.propertyIsEnumerable;
      check(f.call(object,'visible') && f.call(object,symbol));
      check(!f.call(object,'hidden') && !f.call(object,'inherited') && !f.call(object,'missing'));
      check(!Number.propertyIsEnumerable('MAX_VALUE'));
      var calls=0, key={toString:function(){calls++;return 'visible';}};
      check(f.call(object,key) && calls===1);
      try { f.call(null,'x'); throw new Error('expected TypeError'); } catch(e) { check(e instanceof TypeError); }
      check(f.name==='propertyIsEnumerable' && f.length===1);
      print('propertyIsEnumerable ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "propertyIsEnumerable ok\n");
}

#[test]
fn property_descriptors_preserve_fields_and_validate_redefinitions() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('descriptor');}
      function rejects(f){try{f();}catch(e){return e instanceof TypeError;} return false;}
      var o={}, key=Symbol('s');
      Object.defineProperty(o,'x',{value:1,writable:true,enumerable:true,configurable:true});
      Object.defineProperty(o,'x',{value:2});
      var d=Object.getOwnPropertyDescriptor(o,'x');
      check(d.value===2 && d.writable && d.enumerable && d.configurable);
      Object.defineProperty(o,'x',{writable:false,configurable:false});
      Object.defineProperty(o,'x',{value:2});
      check(rejects(function(){Object.defineProperty(o,'x',{value:3});}));
      check(rejects(function(){Object.defineProperty(o,'x',{writable:true});}));
      Object.defineProperty(o,key,{value:NaN}); Object.defineProperty(o,key,{value:NaN});
      Object.defineProperty(o,'zero',{value:0});
      check(rejects(function(){Object.defineProperty(o,'zero',{value:-0});}));
      var setter=function(v){}, getter=function(){return 4;};
      Object.defineProperty(o,'a',{get:getter,set:setter,configurable:true});
      Object.defineProperty(o,'a',{get:undefined});
      d=Object.getOwnPropertyDescriptor(o,'a');
      check(d.get===undefined && d.set===setter && o.a===undefined);
      Object.defineProperty(o,'a',{value:6}); d=Object.getOwnPropertyDescriptor(o,'a');
      check(d.value===6 && !d.writable && d.configurable);
      var order='', target={}, keyObj={toString:function(){order+='k';return 'p';}};
      var desc={get enumerable(){order+='e';return true;}, get configurable(){order+='c';return true;},
                get value(){order+='v';Object.defineProperty(target,'p',{value:10,configurable:true});return 11;},
                get writable(){order+='w';return true;}};
      Object.defineProperty(target,keyObj,desc);
      check(order==='kecvw' && target.p===11);
      check(rejects(function(){Object.defineProperty(o,'bad',{get:null});}));
      check(rejects(function(){Object.defineProperty(o,'bad',{get:undefined,value:1});}));
      print('property descriptors ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "property descriptors ok\n");
}

#[test]
fn number_constants_have_exact_values_and_intrinsic_attributes() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('number constant');}
      check(Number.MAX_VALUE===1.7976931348623157e308);
      check(Number.MIN_VALUE===5e-324 && Number.MIN_VALUE>0);
      check(Number.EPSILON===2.220446049250313e-16);
      check(Number.MAX_SAFE_INTEGER===9007199254740991);
      check(Number.MIN_SAFE_INTEGER===-9007199254740991);
      check(Number.POSITIVE_INFINITY===Infinity && Number.NEGATIVE_INFINITY===-Infinity);
      check(Number.isNaN(Number.NaN) && Number.isFinite(Number.MAX_VALUE));
      var d=Object.getOwnPropertyDescriptor(Number,'MAX_VALUE');
      check(d.value===Number.MAX_VALUE && !d.writable && !d.enumerable && !d.configurable);
      print('number constants ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "number constants ok\n");
}

#[test]
fn assignments_respect_data_and_accessor_descriptors() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('property assignment');}
      function strictWrite(o,k){'use strict'; o[k]=9;}
      function rejected(o,k){try { strictWrite(o,k); } catch(e) { return e instanceof TypeError; } return false;}
      var key=Symbol('key'), proto={}, child=Object.create(proto), got=0;
      Object.defineProperty(proto,'fixed',{value:1});
      Object.defineProperty(proto,key,{value:2});
      child.fixed=3; child[key]=4;
      check(child.fixed===1 && child[key]===2 && !child.hasOwnProperty('fixed') && !child.hasOwnProperty(key));
      check(rejected(child,'fixed') && rejected(child,key));
      Object.defineProperty(child,'own',{value:5});
      check(rejected(child,'own') && child.own===5);
      Object.defineProperty(proto,'getter',{get:function(){return 6;}});
      check(rejected(child,'getter') && child.getter===6);
      Object.defineProperty(proto,'setter',{set:function(v){got=v;}});
      check(child.setter===undefined);
      child.setter=7; check(got===7 && !child.hasOwnProperty('setter'));
      var writable=Symbol('writable'); proto[writable]=1; child[writable]=8;
      check(proto[writable]===1 && child[writable]===8 && child.hasOwnProperty(writable));
      check(Array.prototype.push!==undefined);
      var push=Array.prototype.push; Array.prototype.push=push; check(Array.prototype.push===push);
      print('property assignments ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "property assignments ok\n");
}

#[test]
fn numeric_predicates_distinguish_coercing_globals_from_number_methods() {
    let source = r#"
      var checks=0; function check(ok){checks++;if(!ok)throw new Error('numeric predicate '+checks);}
      check(isNaN(undefined) && isNaN('x') && !isNaN('3'));
      check(isFinite(null) && isFinite('3') && !isFinite(undefined) && !isFinite(Infinity));
      check(Number.isNaN(NaN) && !Number.isNaN('x') && !Number.isNaN(new Number(NaN)));
      check(Number.isFinite(0) && !Number.isFinite(null) && !Number.isFinite(Infinity));
      check(Number.isInteger(-0) && !Number.isInteger(Infinity) && !Number.isInteger(1.5));
      check(Number.isSafeInteger(9007199254740991) && !Number.isSafeInteger(9007199254740992));
      var calls=0; var object={valueOf:function(){calls++;return 3;}};
      check(isFinite(object) && calls===1);
      check(!Number.isFinite(object) && calls===1);
      var threw=0;
      try{isNaN(Symbol());}catch(e){if(e instanceof TypeError)threw++;}
      try{isFinite(1n);}catch(e){if(e instanceof TypeError)threw++;}
      try{new isNaN();}catch(e){if(e instanceof TypeError)threw++;}
      check(threw===3);
      check(isNaN.name==='isNaN' && isNaN.length===1);
      check(!Object.prototype.hasOwnProperty.call(isNaN,'prototype'));
      print('numeric predicates ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "numeric predicates ok\n");
}

#[test]
fn identifier_assignment_resolves_before_evaluating_the_rhs() {
    let source = r#"
      'use strict';
      var observed=0;
      function rhs(){observed++; globalThis.createdOnRhs=5; return 7;}
      var threw=false;
      try { createdOnRhs=rhs(); } catch(e) { threw=e instanceof ReferenceError; }
      if(!threw || observed!==1 || globalThis.createdOnRhs!==5) throw new Error('reference timing');
      var current=1;
      current += (current=4);
      if(current!==5)throw new Error('compound ordering');
      print('reference timing ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "reference timing ok\n");
}

#[test]
fn binding_failures_throw_intrinsic_error_objects() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('binding error');}
      var reached=0;
      try { missingBinding; } catch(e) { check(e instanceof ReferenceError); reached++; }
      function assign(){'use strict'; undeclaredBinding=3;}
      try { assign(); } catch(e) { check(e instanceof ReferenceError); reached++; }
      const immutableBinding=4;
      try { immutableBinding=5; } catch(e) { check(e instanceof TypeError); reached++; }
      check(immutableBinding===4);
      check(typeof missingBinding==='undefined');
      check(reached===3);
      print('binding errors ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "binding errors ok\n"
    );
}

#[test]
fn array_constructor_preserves_element_arguments_without_coercing_them() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('array constructor');}
      var object={valueOf:function(){throw new Error('coerced');}};
      var a=Array('x', undefined, object);
      check(a.length===3 && a[0]==='x' && a[1]===undefined && a[2]===object);
      check(1 in a);
      check(Array(object)[0]===object);
      check(new Array('3')[0]==='3');
      check(new Array(undefined).length===1);
      check(new Array(3).length===3 && !(0 in new Array(3)));
      check(new Array().length===0);
      print(new Array('a','b').concat(Array('c')).join(','));
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "a,b,c\n"
    );
}

#[test]
fn script_directives_are_parsed_before_runtime_initialization() {
    for source in [
        "'use strict'; var implements;",
        "'use strict'; function duplicate(a, a) {}",
        "'use strict'; with ({}) {}",
        "'use strict'; delete identifier;",
    ] {
        let error = compile_javascript(source)
            .err()
            .expect("strict early error");
        assert!(
            format!("{error:#}").starts_with("JAWSM parse:"),
            "{error:#}"
        );
    }
    let source = "var implements = 1; function duplicate(a,a){return a;} print(duplicate(1,2));";
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "2\n"
    );
}

#[test]
fn strictness_is_lexical_and_survives_calls_and_exceptions() {
    let source = r#"
      function check(value) { if (!value) throw new Error('strictness'); }
      function sloppy() { return this; }
      function strict() { 'use strict'; return this; }
      function throwing() { 'use strict'; throw 7; }
      function nested() { 'use strict'; return function () { return this; }; }
      check(sloppy() === globalThis);
      check(strict() === undefined);
      check(strict.call(null) === null);
      check(strict.call(7) === 7);
      check(nested()() === undefined);
      try { throwing(); } catch (e) { check(e === 7); }
      check(sloppy() === globalThis);
      var ignored = 1; 'use strict';
      check(sloppy() === globalThis);
      { 'use strict'; }
      check(sloppy() === globalThis);
      print('lexical strictness ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "lexical strictness ok\n"
    );
}

#[test]
fn repl_cells_do_not_share_script_directives() {
    let mut repl = ferroscript::repl::Repl::new(Some(2 * 1024 * 1024)).unwrap();
    assert!(repl.evaluate("'use strict'; var implements;").is_err());
    repl.evaluate("'use strict'; function strictCell(){return this;}")
        .unwrap();
    repl.evaluate("function sloppyCell(){return this;}")
        .unwrap();
    assert_eq!(
        repl.evaluate("print(strictCell() === undefined); print(sloppyCell() === globalThis);")
            .unwrap(),
        "true\ntrue\n"
    );
}
