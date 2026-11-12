from pathlib import Path
import json
r=Path(__file__).resolve().parent;x=json.loads((r/'summary.json').read_text());lines=[]
def add(s=''):lines.append(s)
add('| Workload | All bytecode calls | Mono arrow calls (%) | Mono `new` calls (%) | Mono `super` calls (%) | Existing guard hits: all / feedback (`new` subset) |')
add('|---|---:|---:|---:|---:|---:|')
for w in x['weights']:
 n=w['name'];cs=x['construct']['counts'][n];b=cs['baseline'];off=cs['construct-off'];v=lambda k:f"{w[k]['calls']:,} ({100*w[k]['calls']/w['total']:.2f}%)"
 allhits=x['existing_guard_totals'][n]['guardtotals'];allhits=allhits['all_guard_hits']+allhits['self_guard_hits']
 add(f"| {n} | {w['total']:,} | {v('arrow')} | {v('construct')} | {v('super')} | {allhits:,} / {b['hits']:,} ({off['construct_hits']:,}) |")
add();add('| Workload | Baseline I (B) | Arrow I gain | Arrow cycles gain | Constructor I gain | Constructor cycles gain |')
add('|---|---:|---:|---:|---:|---:|')
for w in x['weights']:
 n=w['name'];a=x['arrows']['tiered']['workloads'][n];c=x['construct']['tiered']['workloads'][n]
 add(f"| {n} | {c['baseline']['instructions']['median']/1e9:.6f} | {a['gain']['instructions']:+.3f}% | {a['gain']['cycles']:+.2f}% | {c['gain']['instructions']:+.3f}% | {c['gain']['cycles']:+.2f}% |")
add();add('| Workload | Existing sites / hits / misses | Added arrows: sites / hits / misses | Added constructors: sites / hits / misses |')
add('|---|---:|---:|---:|')
for w in x['weights']:
 n=w['name'];a=x['arrows']['counts'][n]['arrows'];cs=x['construct']['counts'][n];b=cs['baseline'];c=cs['construct']
 add(f"| {n} | {b['sites']} / {b['hits']:,} / {b['misses']:,} | {a.get('arrow_sites',0)} / {a.get('arrow_hits',0):,} / {a.get('arrow_misses',0):,} | {c.get('construct_protocol_sites',0)} / {c.get('construct_protocol_hits',0):,} / {c.get('construct_protocol_misses',0):,} |")
add();add('| Workload | Baseline tier text KiB / CPU ms | Arrow Δ text KiB / CPU ms | Constructor Δ text KiB / CPU ms | New vector adapters |')
add('|---|---:|---:|---:|---:|')
for w in x['weights']:
 n=w['name'];a=x['arrows']['stats']['workloads'][n];c=x['construct']['stats']['workloads'][n];b=c['baseline'];z=c['construct'];av=a['arrows'];ab=a['baseline']
 add(f"| {n} | {b['text']['median']/1024:.0f} / {b['cpu_ms']['median']:.2f} | {(av['text']['median']-ab['text']['median'])/1024:+.0f} / {av['cpu_ms']['median']-ab['cpu_ms']['median']:+.2f} | {(z['text']['median']-b['text']['median'])/1024:+.0f} / {z['cpu_ms']['median']-b['cpu_ms']['median']:+.2f} | {z['adapters']['median']} |")
add();add('| Page pair | Baseline I: min / median M | Candidate I: min / median M | I change | Baseline / candidate median cycles M |')
add('|---|---:|---:|---:|---:|')
for k in ['arrows','construct']:
 d=x[k]['page']['results'];b=d['baseline'];a=d[k]
 add(f"| {k} | {b['instructions']['min']/1e6:.6f} / {b['instructions']['median']/1e6:.6f} | {a['instructions']['min']/1e6:.6f} / {a['instructions']['median']/1e6:.6f} | {d['added_percent']:+.4f}% | {b['cycles']['median']/1e6:.3f} / {a['cycles']['median']/1e6:.3f} |")
add();add('| Native control | Arrow I gain | Constructor I gain |')
add('|---|---:|---:|')
for w in x['weights']:
 n=w['name'];add(f"| {n} | {x['arrows']['native']['workloads'][n]['gain']['instructions']:+.5f}% | {x['construct']['native']['workloads'][n]['gain']['instructions']:+.5f}% |")
(r/'tables.md').write_text('\n'.join(lines)+'\n')
