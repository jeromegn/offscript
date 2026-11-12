import pathlib,re,json
R=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe"
src=next((R/'real-dump').glob('unit*'));s=src.read_text();name='fs_scalar_body_function-353';a=s.index('  (func $'+name+'\n');b=s.index('\n  (func ',a+1);frag=s[a:b]
sites=[int(x) for x in re.findall(r'i32\.const (\d+)\s+call \$fs_unit_(?:read|store)_at',frag)]
(R/'real-sites.json').write_text(json.dumps(sites))
(R/'real-fragment.wat').write_text(frag)
print(src,len(frag),sites)
if not (R/'real-sites.json.out').exists():
 print('Wrote real-sites.json; run with FERROSCRIPT_SPEC_READ_SITES pointing to it, then rerun this script.');raise SystemExit(0)
rows={r['site']:r['words'] for r in json.loads((R/'real-sites.json.out').read_text())}
locals='''    (local $spec_receiver anyref)
    (local $spec_object (ref null $Object))
    (local $spec_shape (ref null $PropertyShape))
    (local $spec_key i32)
    (local $spec_site i32)
    (local $spec_value anyref)
'''
# Calibrate shape IDs from this store after validating the observed slots once.
def calibration(globalname,receiver,checks):
 text=f'''global.get ${globalname} i32.eqz if
 i32.const -1 global.set ${globalname}
 block $spec_calibration_{globalname}
 {receiver} local.tee $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_calibration_{globalname}
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_calibration_{globalname}
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_calibration_{globalname}
 local.get $spec_shape struct.get $PropertyShape $attributes ref.is_null i32.eqz br_if $spec_calibration_{globalname}
'''
 for slot,key in checks:
  text+=f'''local.get $spec_object struct.get $PropertyMap $size i32.const {slot} i32.le_u br_if $spec_calibration_{globalname}
 local.get $spec_shape struct.get $PropertyShape $keys i32.const {slot} array.get $I32Array i32.const {key} i32.ne br_if $spec_calibration_{globalname}
'''
 return text+f'''local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.set ${globalname} end end\n'''
# Current Scheduler: list=3, currentTcb=4, currentId=5. TCB: link=0,id=1.
setup=calibration('spec_scheduler_shape','local.get $this',[(3,23816),(4,419808),(5,419828)])
setup+=calibration('spec_tcb_shape','local.get $this i32.const 23816 i32.const 431356 call $fs_unit_read_at',[(0,6316),(1,51476)])
first=frag.index('    call $fs_local_call_enter');frag=frag[:first]+locals+frag[first:]
# Execute calibration after sloppy-this normalization and scope initialization.
needle='    local.get $parentScope\n    local.set $scope\n';frag=frag.replace(needle,needle+setup)
changes=[]
pattern=r'i32\.const (\d+)\s+(?:local\.get \$(assigned-\d+)\s+)?i32\.const (\d+)\s+call \$fs_unit_(read|store)_at'
def replace(m):
 key,assigned,site,op=m.groups();key=int(key);site=int(site);w=rows.get(site)
 if not w:return m.group()
 if op=='read':shape,slot=w[6],w[7]
 else:shape,slot=981,w[0]
 if shape not in [981,990]:return m.group()
 glob='spec_scheduler_shape' if shape==981 else 'spec_tcb_shape'
 if op=='store':prefix=f'local.get ${assigned} local.set $spec_value\n'
 else:prefix=''
 hit=f'local.get $spec_object struct.get $PropertyMap $values i32.const {slot} '+('array.get $PropertyValuesArray local.set $spec_value' if op=='read' else 'local.get $spec_value array.set $PropertyValuesArray')
 fallback=f'local.get $spec_receiver i32.const {key} '+('local.get $spec_value ' if op=='store' else '')+f'i32.const {site} call $fs_unit_{op}_at'+(' local.set $spec_value' if op=='read' else '')
 code=prefix+f'''local.set $spec_receiver
 block $spec_done_{site} block $spec_miss_{site}
 local.get $spec_receiver ref.test (ref $Object) i32.eqz br_if $spec_miss_{site}
 local.get $spec_receiver ref.cast (ref $Object) local.tee $spec_object struct.get $Object $value ref.is_null i32.eqz br_if $spec_miss_{site}
 local.get $spec_object struct.get $PropertyMap $shape local.tee $spec_shape ref.is_null br_if $spec_miss_{site}
 local.get $spec_shape struct.get $PropertyShape $id i32.const 1 i32.add global.get ${glob} i32.ne br_if $spec_miss_{site}
 {hit} br $spec_done_{site} end {fallback} end
'''+('local.get $spec_value' if op=='read' else '')
 changes.append((op,site,shape,slot));return code
frag= re.sub(pattern,replace,frag)
modified=s[:a]+frag+s[b:]
pos=modified.rfind(')');modified=modified[:pos]+'''(global $spec_scheduler_shape (mut i32) (i32.const 0))
(global $spec_tcb_shape (mut i32) (i32.const 0))
'''+modified[pos:]
(R/'real-special.wat').write_text(modified);(R/'real-special-fragment.wat').write_text(frag)
(R/'real-changes.json').write_text(json.dumps(changes,indent=2));print(changes)
