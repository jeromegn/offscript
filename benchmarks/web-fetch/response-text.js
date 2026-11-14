const count = 10000;
const payload='x'.repeat(1024);
(async function(){const start=Date.now();let sum=0;for(let i=0;i<count;i++)sum+=(await new Response(payload).text()).length;console.log(sum,Date.now()-start)})();
