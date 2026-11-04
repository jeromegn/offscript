#!/usr/bin/env python3
"""Peak resident memory of one probe process, separately from native compilation.
The helper process owns exactly one child, so ru_maxrss is not a cumulative
maximum carried over from a preceding case. Runtime peaks include deserialization,
instantiation and startup; they are not incremental register-stack RSS.
"""
import argparse
import json
import subprocess
import sys
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('command',nargs=argparse.REMAINDER)
a=p.parse_args()
if not a.command:p.error('a command is required')
result=subprocess.run(a.command,capture_output=True,text=True,check=True)
import resource
print(json.dumps({'peak_rss_kib':resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
                  'stdout':result.stdout,'command':a.command}))
