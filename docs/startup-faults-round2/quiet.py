"""Shared untimed wait for a quiet pinned-core measurement window."""
import os,time
def snapshot():
 return {b[0]:list(map(int,b[1:9]))for s in open('/proc/stat')if(b:=s.split())and b[0]in['cpu','cpu3','cpu19']}
def busy(a,b):
 return 100*(1-(b[3]+b[4]-a[3]-a[4])/(sum(b)-sum(a)))
def wait_quiet():
 good=0;t=time.monotonic()
 while good<3:
  v=snapshot();time.sleep(.25);w=snapshot();r={k:busy(z,w[k])for k,z in v.items()}
  good=good+1 if r['cpu']<20 and r['cpu3']<12 and r['cpu19']<12 else 0
  if time.monotonic()-t>60:print('waiting for quiet',os.getloadavg(),r,flush=True);t=time.monotonic()
 return {'cpu_busy':r,'load':os.getloadavg()}
