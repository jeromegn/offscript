// Slice shares a 1 MiB backing part; arrayBuffer copies the requested bytes.
const count = +(typeof process==='undefined'?16:process.argv[2]||16);
const source=new Blob([new Uint8Array(1048576)]);
(async function(){const start=Date.now();let checksum=0;for(let i=0;i<count;i++){const b=source.slice(1,1048575);checksum+=(await b.arrayBuffer()).byteLength;}console.log(checksum,Date.now()-start)})();
