import pathlib,re
R=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe";s=next((R/'real-dump').glob('unit*')).read_text();a=s.index('  (func $fs_scalar_body_function-353\n');b=s.index('\n  (func ',a+1);f=s[a:b]
f=f.replace('(func $fs_scalar_body_function-353','(func $spec_schedule_resume',1)
f=re.sub(r'^    \(param \$(?:fs_scalar_arg[0-3]|fs_scalar_count|meta) [^\n]+\n','',f,flags=re.M)
f=f.replace('    (param $this anyref)\n','    (param $this anyref)\n    (param $resume i32)\n    (param $incoming_budget i32)\n')
f=f.replace('    call $fs_local_call_enter\n    local.set $fs_frame_budget','    local.get $incoming_budget\n    local.set $fs_frame_budget')
needle='    local.get $parentScope\n    local.set $scope\n';p=f.index(needle)+len(needle);q=p+re.search(r'    block \$block-',f[p:]).start()
f=f[:p]+'    local.get $resume\n    i32.eqz\n    if\n'+f[p:q]+'    end\n'+f[q:]
idx=s.rfind(')');s=s[:idx]+f+'\n(export "spec_schedule_resume" (func $spec_schedule_resume))\n'+s[idx:]
(R/'resume-copy.wat').write_text(s);(R/'resume-fragment.wat').write_text(f)
