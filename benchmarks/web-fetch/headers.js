// Original equivalent workload, N-minus-zero counters include API work only.
const count = +(typeof process==='undefined' ? 10000 : process.argv[2]||10000);
const pairs=[['a','1'],['b','2'],['c','3'],['d','4'],['e','5'],['f','6'],['g','7'],['h','8'],['i','9'],['j','10']];
const start=Date.now();let checksum=0;
for(let i=0;i<count;i++){const headers=new Headers(pairs);checksum+=headers.get('j').length;}
console.log(checksum,Date.now()-start);
