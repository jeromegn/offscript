use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_copy_within_observes_order_sparse_properties_and_strict_receiver() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Array.copyWithin: ' + message); }
      var method = Array.prototype.copyWithin;
      var descriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'copyWithin');
      check(method.name === 'copyWithin' && method.length === 2, 'builtin metadata');
      check(descriptor.writable && descriptor.configurable && !descriptor.enumerable, 'property descriptor');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'method has no prototype property');
      var constructThrew = false;
      try { new method(); } catch (error) { constructThrew = error instanceof TypeError; }
      check(constructThrew, 'method is not a constructor');
      var toSpliced = Array.prototype.toSpliced;
      check(!Object.prototype.hasOwnProperty.call(toSpliced, 'prototype'), 'toSpliced has no prototype property');
      constructThrew = false;
      try { new toSpliced(); } catch (error) { constructThrew = error instanceof TypeError; }
      check(constructThrew, 'toSpliced is not a constructor');

      var order = '';
      var array = [0, 1, 2, 3, 4];
      var receiver = method.call(array,
        {valueOf:function(){order += 't'; return 1;}},
        {valueOf:function(){order += 's'; return 0;}},
        {valueOf:function(){order += 'e'; return 3;}});
      check(receiver === array && order === 'tse' && array.join(',') === '0,0,1,2,4',
        'ordered conversions, backward overlap, and receiver result');
      check(method.call([0, 1, 2, 3], 0, 2).join(',') === '2,3,2,3', 'default end');
      check(method.call([0, 1, 2], -10, -1).join(',') === '2,1,2', 'negative indices clamp');
      var savedFloor = Math.floor, savedTrunc = Math.trunc;
      try {
        Math.floor = Math.trunc = function(){throw new Error('mutable Math was consulted');};
        check(method.call([0, 1, 2, 3], 1.8, 0.8, 2.8).join(',') === '0,0,1,3',
          'index conversions use intrinsic integer conversion');
      } finally { Math.floor = savedFloor; Math.trunc = savedTrunc; }

      var proto = {};
      Object.defineProperty(proto, '1', {value:'inherited', configurable:true, writable:true});
      var sparse = [0, , 2];
      Object.setPrototypeOf(sparse, proto);
      method.call(sparse, 0, 1, 3);
      check(sparse[0] === 'inherited' && Object.hasOwn(sparse, '0'), 'copies inherited source property');
      var hole = [0, 1, , 3];
      method.call(hole, 0, 2, 3);
      check(!Object.hasOwn(hole, '0'), 'deletes destination when source is a hole');

      var calls = 0, setterCalls = 0, inheritedValue;
      var customProto = {};
      Object.defineProperty(customProto, '1', {
        get:function(){return inheritedValue;},
        set:function(value){setterCalls++; inheritedValue=value;},
        configurable:true
      });
      var generic = Object.create(customProto);
      generic[0] = 0; generic[2] = 2; generic.length = 3;
      Object.defineProperty(generic, '0', {get:function(){calls++;return 9;}, configurable:true});
      var genericResult = method.call(generic, 1, 0, 1);
      check(genericResult === generic && generic[1] === 9 && calls === 1 && setterCalls === 1 &&
        !Object.hasOwn(generic, '1'), 'generic receiver and inherited indexed setter');

      var throws = false;
      try { method.call(null, 0, 0); } catch (error) { throws = error instanceof TypeError; }
      check(throws, 'null receiver throws');
      throws = false;
      try { method.call(undefined, 0, 0); } catch (error) { throws = error instanceof TypeError; }
      check(throws, 'undefined receiver throws');
      var orderBefore = order;
      try { method.call(null, {valueOf:function(){order += 'x';return 0;}}, 0); }
      catch (error) { throws = error instanceof TypeError; }
      check(throws && order === orderBefore, 'receiver coercibility precedes argument coercion');

      var target = {};
      Object.defineProperty(target, '0', {value:1, writable:false, configurable:true});
      target[1] = 2; target.length = 2;
      throws = false;
      try { method.call(target, 0, 1, 2); } catch (error) { throws = error instanceof TypeError; }
      check(throws, 'strict Set failure propagates');
      print('Array.copyWithin ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.copyWithin ok\n"
    );
}
