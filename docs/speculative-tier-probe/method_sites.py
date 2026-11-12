# Recover named Get producers of explicit method-call temporaries from bytecode.
import re,pathlib,collections
root=pathlib.Path(__file__).resolve().parents[2]
s=(root/'src/tier0/runtime.rs').read_text();txt=re.search(r'let lengths = \[(.*?)\n    \];',s,re.S).group(1)
LENGTHS=eval('['+txt.replace('crate::lookups::SITE_BYTES','32')+']')
BRANCH={21,22,23,73,74,91};RETURN={0,19,131}
def method_sites(j):
 rows={(r['record'],r['pc']):r for r in j['rows']}
 result=set()
 for c in j['code']:
  code=bytes(c['bytecode']);base=c['record']+36;ins={};p=0
  while p<len(code):
   op=code[p]
   if op>=len(LENGTHS):break
   length=LENGTHS[op]
   if p+length>len(code):break
   ins[p]=(op,length);p+=length
  if p!=len(code):continue
  def reg(p,k=1):return int.from_bytes(code[p+k:p+k+2],'little')
  incoming={0:{}};queue=collections.deque([0]);queued={0};steps=0
  while queue:
   p=queue.popleft();queued.remove(p);steps+=1
   if steps>2000000:raise ValueError('method dataflow exceeded bound')
   if p not in ins:continue
   op,l=ins[p];state=incoming[p].copy();acc=state.get(-1,frozenset())
   if op==11:state[-1]=frozenset([base+p])
   elif op==6:state[-1]=state.get(reg(p),frozenset())
   elif op==7:
    if acc:state[reg(p)]=acc
    else:state.pop(reg(p),None)
   elif op==90:state.pop(reg(p),None)
   elif op in {12,62,88}:
    row=rows.get((c['record'],base+p))
    if row and row.get('method',0):result.update((c['record'],pc) for pc in state.get(reg(p),frozenset()))
    state[-1]=frozenset()
   elif op not in BRANCH and op not in {10,49,50,51,52,54,55,61,69,70,182,183,185,187}:
    state[-1]=frozenset()
   succ=[] if op in RETURN else [p+l]
   if op in BRANCH:
    target=int.from_bytes(code[p+1:p+5],'little')-base
    if op==21:succ=[]
    succ.append(target)
   for q in succ:
    if q not in ins:continue
    old=incoming.get(q);changed=old is None
    if old is None:incoming[q]=state.copy()
    else:
     for key,value in state.items():
      merged=old.get(key,frozenset())|value
      if merged!=old.get(key,frozenset()):old[key]=merged;changed=True
    if changed and q not in queued:queue.append(q);queued.add(q)
 return result
