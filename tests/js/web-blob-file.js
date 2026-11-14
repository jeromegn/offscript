// Original File API regression; stdout generated with Node 24.16.0.
(async function(){
const out=(n,v)=>console.log(n,v), fail=f=>{try{f();return'none'}catch(e){return e.name}};
const source=new Uint8Array([65,66,67,68]);
const b=new Blob(['é\ud800',source,new DataView(source.buffer,1,2),new Blob(['tail'])],{type:'TEXT/PLAIN'});
source.fill(90);out('meta',b.size+':'+b.type);out('text',await b.text());out('bytes',JSON.stringify([...await b.bytes()]));
const view=new Uint8Array(await b.arrayBuffer());view.fill(0);out('independent',await b.text());
for(const [a,z] of [[undefined,undefined],[-4,undefined],[2,7],[9,1],[-99,99],[Infinity,Infinity],[2,4],[2,6]]) {
 const v=b.slice(a,z,' TEXT/X ');out('slice',v.size+':'+v.type+':'+await v.text());
}
const endings=await new Blob(['a\r\nb\rc\nd'],{endings:'native'}).text();out('endings',endings.replace(/\r/g,'\n'));
for(const v of ['X/Y','\0','é','',null,undefined])out('type',new Blob([],{type:v}).type);
for(const args of [[null],[1],['text'],[[],{endings:'bad'}]])out('invalid',fail(()=>new Blob(...args)));
const f=new File([b],'a/b\ud800.txt',{lastModified:-1,type:'APPLICATION/X'});
out('file',f.name+':'+f.lastModified+':'+f.type+':'+(f.webkitRelativePath===undefined?'':f.webkitRelativePath));out('inherit',f instanceof File&&f instanceof Blob&&Object.getPrototypeOf(File)===Blob);
out('file text',await f.text());out('file slice',f.slice() instanceof Blob&&!(f.slice() instanceof File));
for(const n of [0,-1,1,100000])out('modified',new File([],'x',{lastModified:n}).lastModified);
out('file arity',fail(()=>new File())+','+fail(()=>File([],'x')));
class B extends Blob{}class F extends File{}out('subclass',new B(['x']) instanceof B&&new F([],'x') instanceof F);
const cloned=structuredClone({b:b,f:f,same:b});out('clone',cloned.b instanceof Blob&&cloned.f instanceof File&&cloned.same===cloned.b);out('clone data',await cloned.f.text());
const stream=b.stream(),reader=stream.getReader();let data=[];
while(true){const item=await reader.read();if(item.done)break;data.push(...item.value)}out('stream',JSON.stringify(data));
const byob=b.stream().getReader({mode:'byob'});const r=await byob.read(new Uint8Array(3));out('byob',JSON.stringify([...r.value]));await byob.cancel();
const large=new Blob([new Uint8Array(1048576).fill(7)]), lr=large.stream().getReader();let total=0;
while(true){const item=await lr.read();if(item.done)break;if(item.value[0]!==7||item.value[item.value.length-1]!==7)throw Error('stream data');total+=item.value.byteLength;item.value[0]=0;}
out('large stream',total);out('stream isolation',new Uint8Array(await large.arrayBuffer())[0]);
const lbr=large.stream().getReader({mode:'byob'});let byobTotal=0;
while(true){const item=await lbr.read(new Uint8Array(new ArrayBuffer(32774),3,32768));if(item.done)break;if(item.value[0]!==7||item.value[item.value.length-1]!==7)throw Error('BYOB data');byobTotal+=item.value.byteLength;}
out('large BYOB',byobTotal);
const url=URL.createObjectURL(b),url2=URL.createObjectURL(b);out('object URL',url.startsWith('blob:')&&url!==url2);URL.revokeObjectURL(url);URL.revokeObjectURL(url2);URL.revokeObjectURL(url);out('invalid URL',fail(()=>URL.createObjectURL({})));
if(typeof JAWSM!=='undefined') {
 const emptyReader=new Blob().stream().getReader({mode:'byob'});if(!(await emptyReader.read(new Uint8Array(1))).done)throw Error('empty BYOB');
 if(endings!=='a\nb\nc\nd')throw Error('native endings');
 if(b.slice(1.5,4.5).size!==2||b.slice(2.5,5.5).size!==4)throw Error('Clamp ties to even');
 if(f.webkitRelativePath!=='')throw Error('relative path');
 if(fail(()=>new File(undefined,'x'))!=='TypeError')throw Error('required sequence');
 for(const [n,expected] of [[1.9,1],[-1.9,-1],[Infinity,0],[NaN,0],[2**63,-(2**63)],[2**64,0]])if(new File([],'x',{lastModified:n}).lastModified!==expected)throw Error('long long');
 for(const C of [Blob,File])for(const key of Object.getOwnPropertyNames(C.prototype)){const d=Object.getOwnPropertyDescriptor(C.prototype,key);for(const fn of [d.value,d.get,d.set])if(typeof fn==='function'&&!Function.prototype.toString.call(fn).includes('[native code]'))throw Error('native '+key)}
}
out('native',true);
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e});
