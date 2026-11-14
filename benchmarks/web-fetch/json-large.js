const count = 32;
const payload=JSON.stringify({text:'x'.repeat(1048565)});
(async function(){const start=Date.now();let sum=0;for(let i=0;i<count;i++)sum+=(await new Response(payload).json()).text.length;console.log(sum,Date.now()-start)})();
