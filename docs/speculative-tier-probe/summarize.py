import json,pathlib,collections,statistics,re
from method_sites import method_sites
ROOT=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe"
opnames=re.search(r'enum Op \{(.*?)\n\}',(ROOT.parents[1]/'src/tier0.rs').read_text(),re.S).group(1)
OPS=[x.strip().strip(',') for x in opnames.splitlines() if x.strip() and not x.strip().startswith('//')]
CALL={OPS.index(n) for n in ['Call','TailCall','Construct','CallSpread','ConstructSpread','SuperCall','SuperCallSpread','LexicalSuperCall','LexicalSuperCallSpread']}
MATH={OPS.index(n) for n in ['Add','Sub','Mul','Div','Rem','Equal','NotEqual','LooseEqual','LooseNotEqual','Less','LessEqual','Greater','GreaterEqual','BitAnd','BitOr','BitXor','Shl','Shr','Ushr','Neg','Plus','BitNot','Increment','Decrement','Numeric','Exp','Int32','Uint32']}
NAMED={11,54,49}; ELEMENT={53,55}
def u64(w,b):i=b//4;return w[i]+(w[i+1]<<32)
def load(name,v):
 j=json.loads((ROOT/'counts'/name/v/'feedback.json').read_text());rs=[]
 for r in j['rows']:
  w=r['words'];r=dict(pc=w[2],record=w[3],id=w[4],op=w[5],count=u64(w,24),card=w[8],sigs=w[9:13],mask=w[14],depth=[u64(w,64+i*8) for i in range(8)],element=[u64(w,128+i*8) for i in range(24)],own_data=u64(w,432),own_writable=u64(w,440),unknown=u64(w,424),numeric_array=u64(w,408),cell_array=u64(w,416),source=w[80],callee=w[81],codecard=w[85],method=u64(w,400),methodread=u64(w,368),back=u64(w,376),overflow31=u64(w,384),overflow32=u64(w,392))
  r['key']=(r['id'],r['pc']-r['record'],r['op']);rs.append(r)
 j['rows']=rs;return j

def summarise(name):
 n=load(name,'n'); methods=method_sites(n);z=load(name,'0') if name!='page' else {'rows':[]}
 zero={r['key']:r for r in z['rows']}
 for r in n['rows']:
  rz=zero.get(r['key'],{})
  r['net']=max(0,r['count']-rz.get('count',0))
  for f in ['depth','element']:r['net_'+f]=[max(0,a-b) for a,b in zip(r[f],rz.get(f,[0]*len(r[f])))]
  for f in ['back','overflow31','overflow32','methodread','method','unknown','numeric_array','cell_array','own_data','own_writable']:r['net_'+f]=max(0,r[f]-rz.get(f,0))
 bc_by_record={c['record']:c for c in n['code']}
 loop_ranges=[]
 for r in sorted(n['rows'],key=lambda r:-r['net_back'])[:20]:
  if not r['net_back']:continue
  code=bc_by_record[r['record']]['bytecode'];off=r['pc']-r['record']-36
  target=int.from_bytes(bytes(code[off+1:off+5]),'little')
  loop_ranges.append((r['id'],target,r['pc']))
 for r in n['rows']:r['in_loop']=any(i==r['id'] and a<=r['pc']<=b for i,a,b in loop_ranges)
 def rows(ops):return [r for r in n['rows'] if r['op'] in ops and r['net']]
 def shares(rs,card='card'):
  t=sum(r['net'] for r in rs);cs=[sum(r['net'] for r in rs if (r[card]==1 if i==0 else 2<=r[card]<=4 if i==1 else r[card]>4)) for i in range(3)]
  return dict(count=t,sites=len(rs),shares=[round(100*x/t,3) if t else 0 for x in cs],eligible=sum(r['net'] for r in rs if r['card']==1 and r['sigs'][0]<0x80000000 and not r['unknown']))
 call=shares(rows(CALL));call['kinds']={k:shares([r for r in rows(CALL) if (r['op'] in {63,89,133,134,139,140} if k=='new' else r['op'] in {12,62,88} and bool(r['method'])==(k=='method'))]) for k in ['plain','method','new']};call['code']=shares(rows(CALL),'codecard')
 bc={c['record']:c for c in n['code']};fn={f['id']:f['record'] for f in n['functions']}
 hist=collections.Counter();sizes=[];js_mono=0;js_small=0
 for r in rows(CALL):
  if r['card']!=1:continue
  code=bc.get(fn.get(r['callee'])) if r['source'] else None
  length=len(code['bytecode']) if code else None
  if length is not None and r['op'] in {12,62,88}:
   js_mono+=r['net']
   if length<=128:js_small+=r['net']
  bucket='builtin/native' if length is None else '<=32' if length<=32 else '33-128' if length<=128 else '129-512' if length<=512 else '>512'
  hist[bucket]+=r['net']
  if length is not None:sizes.append((length,r['net']))
 def quantile(xs,p):
  t=sum(c for x,c in xs);a=0
  for x,c in sorted(xs):
   a+=c
   if a>=t*p:return x
 call['js_mono']=js_mono;call['js_small']=js_small;call['size_hist']=dict(hist);call['bytecode_p50']=quantile(sizes,.5);call['bytecode_p90']=quantile(sizes,.9);call['method_count']=sum(r['net_method'] for r in rows(CALL))
 named={}
 for title,ops in [('read',{11}),('write',{54}),('define',{49}),('method-read',{11}),('super-read',{125}),('super-write',{127})]:
  rs=rows(ops)
  if title=='method-read':rs=[r for r in rs if (r['record'],r['pc']) in methods]
  v=shares(rs); known=[r for r in rs if not r['unknown']]; v['known_shares']=shares(known)['shares']; v['unknown_site_count']=sum(r['net'] for r in rs if r['unknown']); v['depth']=[sum(r['net_depth'][i] for r in rs) for i in range(8)];v['compact_mono_count']=sum(r['net'] for r in rs if r['card']==1 and r['sigs'][0]<0x80000000)
  v['compact_mono_data']=sum(r['net_own_data'] for r in rs if r['card']==1 and not r['unknown']); v['compact_mono_writable']=sum(r['net_own_writable'] for r in rs if r['card']==1 and not r['unknown']); v['compact_mono_own']=sum(r['net_depth'][0] for r in rs if r['card']==1 and r['sigs'][0]<0x80000000)
  named[title]=v
 element={}
 for title,ops in [('read',{53,126}),('write',{55,128})]:
  rs=rows(ops);element[title]=dict(loop_array_integer=sum(r['net_element'][0] for r in rs if r['in_loop']),count=sum(r['net'] for r in rs),numeric_array=sum(r['net_numeric_array'] for r in rs),cell_array=sum(r['net_cell_array'] for r in rs),kinds=[[sum(r['net_element'][i*4+k] for r in rs) for k in range(4)] for i in range(6)])
 math=rows(MATH);t=sum(r['net'] for r in math);numbers=(1<<0)|(1<<1)|(1<<4)|(1<<5)
 arith=dict(loop_total=sum(r['net'] for r in math if r['in_loop']),loop_si=sum(r['net'] for r in math if r['mask']==1 and r['in_loop']),loop_number=sum(r['net'] for r in math if r['mask'] and not r['mask']&~numbers and r['mask']!=1 and r['in_loop']),count=t,si=sum(r['net'] for r in math if r['mask']==1),number=sum(r['net'] for r in math if r['mask'] and not r['mask']&~numbers and r['mask']!=1),mixed=sum(r['net'] for r in math if r['mask']&~numbers),overflow31=sum(r['net_overflow31'] for r in math),overflow32=sum(r['net_overflow32'] for r in math),pairs={str(mask):sum(r['net'] for r in math if r['mask']==mask) for mask in sorted(set(r['mask'] for r in math))})
 arith['overflow_by_class']={k:{str(bits):sum(r['net_overflow'+str(bits)] for r in math if (r['mask']==1 if k=='si' else r['mask'] and not r['mask']&~numbers and r['mask']!=1 if k=='number' else bool(r['mask']&~numbers))) for bits in [31,32]} for k in ['si','number','mixed']}
 funcs=collections.Counter();total=sum(r['net'] for r in n['rows'])
 for r in n['rows']:funcs[r['id']]+=r['net']
 hot=funcs.most_common();heat={str(k):100*sum(c for i,c in hot[:k])/total if total else 0 for k in [1,5,20,100]}
 loops=sorted([dict(id=r['id'],offset=r['pc']-r['record'],iterations=r['net_back'],op=OPS[r['op']]) for r in n['rows'] if r['net_back']],key=lambda x:-x['iterations'])[:20]
 names={x['id']:x for x in n['names']}
 hotfun=[dict(id=i,count=c,bytecode=len(bc.get(fn.get(i),{}).get('bytecode',[])),text=names.get(i,{}).get('text','')[:120]) for i,c in hot[:20]]
 return dict(name=name,total_bytecodes=total,calls=call,named=named,element=element,math=arith,heat=heat,loops=loops,hot_functions=hotfun)
if __name__=='__main__':
 all=[]
 for name in 'app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-acorn tooling-prettier zoo-richards zoo-raytrace zoo-deltablue zoo-navier-stokes page'.split():
  try:s=summarise(name);all.append(s);print(name,s['total_bytecodes'],'calls',s['calls']['shares'],'read',s['named']['read']['shares'],'math',s['math']['si'],s['math']['number'],s['math']['mixed'],'heat',s['heat'])
  except Exception as e:print(name,type(e).__name__,str(e))
 (ROOT/'summary.json').write_text(json.dumps(all,indent=2))
