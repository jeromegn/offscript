const count = 10000;
const headers={a:'1',b:'2',c:'3'};
const payload='x'.repeat(1024);
const start=Date.now();let sum=0;for(let i=0;i<count;i++){const r=new Request('https://example.test/path',{method:'post',headers,body:payload});sum+=r.method.length;}console.log(sum,Date.now()-start);
