import json,pathlib,statistics
R=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe"
S=json.loads((R/'summary.json').read_text());P=json.loads((R/'perf-summary.json').read_text());K=P['kernels']
def ins(k):return K[k]['instructions']['median']
dR=ins('read_current')-ins('read_inline');dW=ins('write_current')-ins('write_inline');dD=ins('method_generic')-ins('method_direct');dI=ins('method_direct')-ins('method_inlined')
dM=(ins('counter_current')-ins('counter_i32'))/3;dF=(ins('counter_current')-ins('counter_f64'))/3
dE=max(0,ins('sum_current')-ins('sum_i32')-5*dM)
out=[]
for s in S:
 I=P['tiered'][s['name']]['instructions']['median'];m=s['math'];nr=s['named']['read'];nw=s['named']['write']
 p1=nr['compact_mono_data']*dR+nw['compact_mono_writable']*dW
 p2=s['calls']['js_mono']*dD;p2inline=p2+s['calls']['js_small']*dI
 q=(m['loop_si']+m['loop_number'])/m['loop_total'] if m['loop_total'] else 0
 p3=m['loop_si']*dM+m['loop_number']*dF+s['element']['read']['loop_array_integer']*q*dE
 out.append(dict(name=s['name'],instructions=I,stage1=100*p1/I,stage2_direct=100*p2/I,stage2_inline=100*p2inline/I,stage3=100*p3/I,total_low=100*(p1+p2+p3)/I,total_high=100*(p1+p2inline+p3)/I,numeric_loop_share=q))
result=dict(costs=dict(read=dR,write=dW,direct=dD,inline_extra=dI,integer_math=dM,number_math=dF,element=dE),workloads=out)
(R/'estimate.json').write_text(json.dumps(result,indent=2));print(result['costs'])
for x in out:print(x['name'],*[round(x[k],2) for k in ['stage1','stage2_direct','stage2_inline','stage3','total_low','total_high']])
