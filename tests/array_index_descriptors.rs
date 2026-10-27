use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn dense_arrays_honor_index_descriptors_and_inherited_accessors() {
    let source = r#"
      var step = 0; function check(ok) { step++; if (!ok) throw new Error('array index ' + step); }
      function typeError(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      var a = [1,2,3]; Object.defineProperty(a,'0',{value:7,writable:false});
      var d = Object.getOwnPropertyDescriptor(a,'0');
      check(a[0] === 7 && d.value === 7 && !d.writable && d.enumerable && d.configurable);
      a[0] = 9; check(a[0] === 7 && !Reflect.set(a,'0',9));
      check(typeError(function(){ 'use strict'; a[0] = 9; }));
      Object.defineProperty(a,'0',{writable:true}); a[0] = 8; check(a[0] === 8);
      check(delete a[0] && !Object.hasOwn(a,'0') && a[0] === undefined && a.length === 3);
      var calls=0, gotThis=false;
      Object.defineProperty(a,'1',{get:function(){return 30;},set:function(v){calls=v;gotThis=this===a;},configurable:true,enumerable:true});
      check(a[1] === 30 && Object.hasOwn(a,'1')); a[1]=25; check(calls===25 && gotThis && a[1]===30);
      check(Reflect.set(a,'1',26) && calls===26 && Reflect.get(a,'1')===30);
      check(delete a[1] && a[1]===undefined && !Object.hasOwn(a,'1'));
      var inherited=0, getterThis=false, proto={};
      Object.defineProperty(proto,'0',{get:function(){getterThis=this===holes;return 44;},set:function(v){inherited=v;getterThis=this===holes;},configurable:true});
      var holes = new Array(2); Object.setPrototypeOf(holes,proto);
      check(holes[0]===44 && getterThis && !Object.hasOwn(holes,'0'));
      holes[0]=55; check(inherited===55 && getterThis && !Object.hasOwn(holes,'0'));
      holes[1]=5; check(holes[1]===5 && Object.hasOwn(holes,'1'));
      Object.defineProperty(holes,'4',{value:77,writable:true,configurable:true});
      check(holes.length===5 && holes[4]===77 && Object.hasOwn(holes,'4'));
      holes[4]=78; check(holes[4]===78);
      var fixed=[1,2]; Object.defineProperty(fixed,'1',{configurable:false});
      check(!delete fixed[1] && fixed[1]===2);
      check(!Reflect.defineProperty(fixed,'length',{value:0}) && fixed.length===2 && fixed[1]===2);
      var regular=new Array(100); for(var i=0;i<100;i++) regular[i]=i;
      var sum=0; for(var j=0;j<100;j++) sum+=regular[j]; check(sum===4950);
      var hits=0; Object.defineProperty(Array.prototype,'0',{get:function(){return 81;},set:function(v){hits=v;},configurable:true});
      var inheritedHole=new Array(1); check(inheritedHole[0]===81); inheritedHole[0]=93;
      check(hits===93 && !Object.hasOwn(inheritedHole,'0')); delete Array.prototype[0];
      Object.defineProperty(Array.prototype,'0',{get:function(){return 82;},configurable:true});
      check(new Array(1)[0]===82); delete Array.prototype[0];
      print('array index descriptors ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "array index descriptors ok\n"
        );
    }
}

#[test]
fn intrinsic_prototype_mutations_invalidate_plain_hole_guard() {
    let cases = [
        r#"Object.prototype[0]=17; var a=new Array(1); if(a[0]!==17) throw new Error('Object prototype'); delete Object.prototype[0]; print('guard ok');"#,
        r#"Reflect.defineProperty(Array.prototype,'0',{get:function(){return 21;},configurable:true}); var a=new Array(1); if(a[0]!==21) throw new Error('Reflect define'); delete Array.prototype[0]; print('guard ok');"#,
        r#"var old=Object.getPrototypeOf(Array.prototype), p={}; Object.defineProperty(p,'0',{get:function(){return 31;}}); Object.setPrototypeOf(Array.prototype,p); var a=new Array(1); if(a[0]!==31) throw new Error('prototype chain'); Object.setPrototypeOf(Array.prototype,old); print('guard ok');"#,
    ];
    for source in cases {
        let artifact =
            compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "guard ok\n");
    }
}

#[test]
fn defining_array_indices_respects_live_nonwritable_length() {
    let source = r#"
      var step=0; function check(ok) { step++; if (!ok) throw new Error('locked array length ' + step); }
      function typeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      var a=[10]; Object.defineProperty(a,'length',{writable:false});
      check(Reflect.defineProperty(a,'1',{value:20,writable:true,configurable:true}) === false);
      check(a.length===1 && a[0]===10 && !Object.hasOwn(a,'1') && a[1]===undefined);
      check(typeError(function(){Object.defineProperty(a,'4',{value:40});}));
      check(a.length===1 && a[0]===10 && !Object.hasOwn(a,'4'));
      check(Reflect.defineProperty(a,'0',{value:11}) && a.length===1 && a[0]===11);
      check(Object.defineProperty(a,'4294967295',{value:12})===a && a.length===1 && a['4294967295']===12);
      var b=[5], locking={get value(){Object.defineProperty(b,'length',{writable:false}); return 9;}};
      check(!Reflect.defineProperty(b,'1',locking) && b.length===1 && b[0]===5 && !Object.hasOwn(b,'1'));
      var c=[5], growing={get value(){c.length=3; Object.defineProperty(c,'length',{writable:false}); return 9;}};
      check(Object.defineProperty(c,'2',growing)===c && c.length===3 && c[2]===9 && !Object.hasOwn(c,'1'));
      check(!Reflect.defineProperty(c,'3',{value:12}) && c.length===3 && !Object.hasOwn(c,'3'));
      print('locked array length ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "locked array length ok\n"
        );
    }
}
