const count = 32;
const file=new File([new Uint8Array(1048576)],'file.bin',{type:'application/octet-stream'});
(async function(){const start=Date.now();let sum=0;for(let i=0;i<count;i++){const f=new FormData;f.append('name','value');f.append('file',file);const r=new Response(f);const decoded=await r.formData();sum+=decoded.get('file').size;}console.log(sum,Date.now()-start)})();
