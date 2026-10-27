use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn sixteen_bit_typed_arrays_use_shared_buffer_views() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('16-bit typed array '+step);}
      function throws(fn,C){try{fn();}catch(e){return e instanceof C;}return false;}
      var u=new Uint16Array([0,1,-1,65536,65537,1.9,NaN,Infinity]);
      check(new Uint16Array(2).length===2 && new Uint16Array('2').length===2 && new Uint16Array(null).length===0);
      check(u.length===8 && u.byteLength===16 && u.BYTES_PER_ELEMENT===2);
      check(u[0]===0 && u[1]===1 && u[2]===65535 && u[3]===0 && u[4]===1 && u[5]===1 && u[6]===0 && u[7]===0);
      var s=new Int16Array([32767,32768,65535,65536,-32769,1.9]);
      check(s[0]===32767 && s[1]===-32768 && s[2]===-1 && s[3]===0 && s[4]===32767 && s[5]===1);
      check(s.BYTES_PER_ELEMENT===2 && Int16Array.BYTES_PER_ELEMENT===2 && Uint16Array.BYTES_PER_ELEMENT===2);
      check(Object.prototype.toString.call(u)==='[object Uint16Array]' && Object.prototype.toString.call(s)==='[object Int16Array]');
      check(u instanceof Uint16Array && !(u instanceof Int16Array) && ArrayBuffer.isView(u));
      check(Object.getPrototypeOf(Uint16Array.prototype)===Object.getPrototypeOf(Int8Array.prototype));
      check(s.values().next().value===32767 && s.values().next().done===false);
      check(Object.getOwnPropertyDescriptor(u,'2').value===65535);

      var buffer=new ArrayBuffer(4), words=new Uint16Array(buffer), bytes=new Uint8Array(buffer), dv=new DataView(buffer);
      words[0]=0x1234; check(bytes[0]===0x34 && bytes[1]===0x12 && words.buffer===buffer && words.byteOffset===0);
      dv.setUint16(0,0xabcd,false); check(words[0]===0xcdab);
      dv.setUint16(0,0xabcd,true); check(words[0]===0xabcd);
      words[1]=-2; check(bytes[2]===254 && bytes[3]===255);
      var signed=new Int16Array(buffer); check(signed[0]===-21555 && signed[1]===-2);
      var copied=new Int16Array(new Uint16Array([65535,32768]));
      check(copied[0]===-1 && copied[1]===-32768 && copied.buffer!==u.buffer);
      var legacySigned=new Int8Array([-128,-1,0,127]);
      var legacyUnsigned=new Uint8Array(legacySigned), legacyClamped=new Uint8ClampedArray(legacySigned);
      check(legacyUnsigned[0]===128 && legacyUnsigned[1]===255 && legacyUnsigned[3]===127);
      check(legacyClamped[0]===0 && legacyClamped[1]===0 && legacyClamped[3]===127);
      var legacySignedCopy=new Int8Array(new Uint8Array([128,255,127]));
      check(legacySignedCopy[0]===-128 && legacySignedCopy[1]===-1 && legacySignedCopy[2]===127);

      var viewBuffer=new ArrayBuffer(8,{maxByteLength:12});
      var tracking=new Uint16Array(viewBuffer,2), fixed=new Int16Array(viewBuffer,2,2);
      tracking[0]=1234; fixed[1]=-2;
      check(tracking.length===3 && tracking.byteLength===6 && tracking[1]===65534 && fixed.length===2 && fixed.byteLength===4);
      viewBuffer.resize(5); check(tracking.length===1 && tracking.byteLength===2 && tracking[0]===1234 && fixed.length===0);
      viewBuffer.resize(4); check(tracking.length===1 && tracking[0]===1234 && fixed.length===0 && fixed[0]===undefined);
      viewBuffer.resize(8); check(tracking.length===3 && fixed.length===2 && fixed[1]===0);
      fixed[1]=-2; check(tracking[1]===65534);
      check(throws(function(){new Uint16Array(viewBuffer,1);},RangeError));
      check(throws(function(){new Uint16Array(new ArrayBuffer(3));},RangeError));
      check(throws(function(){new Int16Array(new ArrayBuffer(3),0,2);},RangeError));
      var offsetOrder='', misalignedOffset={valueOf:function(){offsetOrder+='o';return 1;}}, unusedLength={valueOf:function(){offsetOrder+='l';return 1;}};
      check(throws(function(){new Uint16Array(viewBuffer,misalignedOffset,unusedLength);},RangeError) && offsetOrder==='o');
      var resizeOrder='', constructionBuffer=new ArrayBuffer(4,{maxByteLength:8});
      var resizeOffset={valueOf:function(){resizeOrder+='o';constructionBuffer.resize(2);return 0;}};
      var resizeLength={valueOf:function(){resizeOrder+='l';constructionBuffer.resize(8);return 3;}};
      var resizedView=new Uint16Array(constructionBuffer,resizeOffset,resizeLength);
      check(resizeOrder==='ol' && resizedView.length===3 && resizedView.byteLength===6);
      check(throws(function(){Object.getPrototypeOf(Uint8Array.prototype).values.call({});},TypeError));
      check(words.values().next().value===0xabcd);
      check(Uint16Array.name==='Uint16Array' && Uint16Array.length===3);
      var descriptor=Object.getOwnPropertyDescriptor(Uint16Array.prototype,'BYTES_PER_ELEMENT');
      check(descriptor.value===2 && !descriptor.writable && !descriptor.enumerable && !descriptor.configurable);
      print('16-bit typed arrays ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "16-bit typed arrays ok\n"
        );
    }
}
