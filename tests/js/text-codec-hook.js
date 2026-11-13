'use strict';
// The extension is Ferroscript-specific; stdout is generated with Node too.
if (typeof JAWSM === 'object') {
  const calls=[];
  let delegate;
  JAWSM.textDecoderFallback=function(label,options) {
    if (this!==JAWSM) throw new Error('hook receiver');
    calls.push(label);
    if(label==='x-throw')throw new SyntaxError('factory error');
    if(label!=='windows-1252')return null;
    delegate={encoding:'windows-1252',fatal:!!options.fatal,ignoreBOM:!!options.ignoreBOM,
      decode(input,options) {
        if(this!==delegate)throw new Error('delegate receiver');
        if(options && options.stream)return 'stream';
        const bytes=new Uint8Array(input.buffer,input.byteOffset,input.byteLength);
        return bytes.length===2 && bytes[0]===65 && bytes[1]===128?'A€':'other';
      }};
    return delegate;
  };
  let read=0;
  const d=new TextDecoder(' \tWINDOWS-1252\r ',{get fatal(){read++;return true;},get ignoreBOM(){read++;return false;}});
  if(read!==2||calls.join(',')!=='windows-1252'||!(d instanceof TextDecoder)||d.encoding!=='windows-1252'||!d.fatal||d.ignoreBOM)throw new Error('legacy construction');
  if(d.decode(new Uint8Array([65,128]))!=='A€'||d.decode(undefined,{stream:true})!=='stream')throw new Error('legacy decode');
  const n=calls.length;
  new TextDecoder('utf8');new TextDecoder('utf-16le');
  if(calls.length!==n)throw new Error('native used hook');
  let failure='';try{new TextDecoder('unknown');}catch(e){failure=e.name;}
  if(failure!=='RangeError')throw new Error('unknown label');
  failure='';try{new TextDecoder('x-throw');}catch(e){failure=e.name;}
  if(failure!=='SyntaxError')throw new Error('hook exception');
  delete JAWSM.textDecoderFallback;
  if(d.decode(new Uint8Array([65,128]))!=='A€')throw new Error('delegate lifetime');
  failure='';try{new TextDecoder('windows-1252');}catch(e){failure=e.name;}
  if(failure!=='RangeError')throw new Error('absent hook');
}
console.log('codec hook ok');
