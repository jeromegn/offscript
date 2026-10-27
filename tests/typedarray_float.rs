use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn float_typed_arrays_use_shared_buffer_views() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('float typed array '+step);}
      function throws(fn,C){try{fn();}catch(e){return e instanceof C;}return false;}
      var f=new Float32Array([1,-0,1.0000000596046448,Infinity,NaN]);
      check(f.length===5 && f.byteLength===20 && f.BYTES_PER_ELEMENT===4 && Float32Array.BYTES_PER_ELEMENT===4);
      check(f[0]===1 && 1/f[1]===-Infinity && f[2]===1 && f[3]===Infinity && f[4]!==f[4]);
      check(Object.prototype.toString.call(f)==='[object Float32Array]' && f instanceof Float32Array && ArrayBuffer.isView(f));
      check(Object.getOwnPropertyDescriptor(f,'2').value===1 && f.values().next().value===1);
      Object.defineProperty(f,'0',{value:2.5}); check(f[0]===2.5);
      check(Reflect.set(f,'0',-0) && 1/f[0]===-Infinity);
      var f64=new Float64Array([Math.PI,-0,Number.MIN_VALUE,Infinity,NaN]);
      check(f64.length===5 && f64.byteLength===40 && f64.BYTES_PER_ELEMENT===8 && Float64Array.BYTES_PER_ELEMENT===8);
      check(f64[0]===Math.PI && 1/f64[1]===-Infinity && f64[2]===Number.MIN_VALUE && f64[3]===Infinity && f64[4]!==f64[4]);
      check(Object.prototype.toString.call(f64)==='[object Float64Array]' && f64 instanceof Float64Array);
      var buffer=new ArrayBuffer(16), bytes=new Uint8Array(buffer), dv=new DataView(buffer);
      var words32=new Float32Array(buffer,0,2), words64=new Float64Array(buffer,0,2);
      words32[0]=1; check(bytes[0]===0 && bytes[1]===0 && bytes[2]===128 && bytes[3]===63 && dv.getFloat32(0,true)===1);
      dv.setFloat64(0,Math.PI,true); check(words64[0]===Math.PI);
      words64[1]=-0; check(1/dv.getFloat64(8,true)===-Infinity);
      var nan32Buffer=new ArrayBuffer(4), nan32View=new DataView(nan32Buffer);
      nan32View.setUint32(0,0x7fc01234,true);
      var nan32Source=new Float32Array(nan32Buffer), nan32Copy=new Float32Array(nan32Source);
      check(nan32Source[0]!==nan32Source[0] && new Uint32Array(nan32Buffer)[0]===0x7fc01234);
      check(new Uint32Array(nan32Copy.buffer)[0]===0x7fc01234);
      var nan64Buffer=new ArrayBuffer(8), nan64Bytes=new Uint8Array(nan64Buffer), nan64View=new DataView(nan64Buffer);
      nan64View.setUint32(0,0x01234567,true); nan64View.setUint32(4,0x7ff81234,true);
      var nan64Source=new Float64Array(nan64Buffer), nan64Copy=new Float64Array(nan64Source);
      check(nan64Source[0]!==nan64Source[0] && new Uint32Array(nan64Copy.buffer)[0]===0x01234567);
      check(new Uint32Array(nan64Copy.buffer)[1]===0x7ff81234);
      var f32copy=new Float32Array(new Int32Array([16777217,-1,0]));
      var f64copy=new Float64Array(new Float32Array([1.5,-2.25,NaN]));
      var i32copy=new Int32Array(new Float64Array([3.9,-3.9,4294967297,NaN,Infinity,-Infinity]));
      var u32copy=new Uint32Array(new Float64Array([-1,4294967297,NaN]));
      var clampCopy=new Uint8ClampedArray(new Float64Array([1.5,2.5,NaN,Infinity]));
      check(f32copy[0]===16777216 && f32copy[1]===-1 && f32copy[2]===0);
      check(f64copy[0]===1.5 && f64copy[1]===-2.25 && f64copy[2]!==f64copy[2]);
      check(i32copy[0]===3 && i32copy[1]===-3 && i32copy[2]===1 && i32copy[3]===0 && i32copy[4]===0 && i32copy[5]===0);
      check(u32copy[0]===4294967295 && u32copy[1]===1 && u32copy[2]===0);
      check(clampCopy[0]===2 && clampCopy[1]===2 && clampCopy[2]===0 && clampCopy[3]===255);
      var count=0, value={valueOf:function(){count++;return 7.25;}};
      f[99]=value; f[-1]=value; check(count===2 && !Object.prototype.hasOwnProperty.call(f,'99'));
      var growing=new ArrayBuffer(4,{maxByteLength:8}), growingView=new Float32Array(growing);
      growingView[1]={valueOf:function(){growing.resize(8);return 4.5;}};
      check(growingView.length===2 && growingView[1]===4.5);
      check(throws(function(){new Float32Array(buffer,2);},RangeError));
      check(throws(function(){new Float64Array(buffer,4);},RangeError));
      var order='', resizable=new ArrayBuffer(16,{maxByteLength:24});
      var badOffset={valueOf:function(){order+='o';return 4;}}, unusedLength={valueOf:function(){order+='l';return 1;}};
      check(throws(function(){new Float64Array(resizable,badOffset,unusedLength);},RangeError) && order==='o');
      order='';
      var offset={valueOf:function(){order+='o';return 0;}}, length={valueOf:function(){order+='l';resizable.resize(24);return 3;}};
      var resized=new Float64Array(resizable,offset,length);
      check(order==='ol' && resized.length===3 && resized.byteLength===24);
      var tracking=new Float64Array(resizable,8), fixed=new Float32Array(resizable,8,4);
      resizable.resize(15); check(tracking.length===0 && tracking.byteLength===0 && fixed.length===0);
      resizable.resize(24); check(tracking.length===2 && fixed.length===4);
      check(Float32Array.name==='Float32Array' && Float32Array.length===3 && Float64Array.length===3);
      check(Object.getPrototypeOf(Float32Array.prototype)===Object.getPrototypeOf(Int32Array.prototype));
      print('float typed arrays ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "float typed arrays ok\n");
    }
}
