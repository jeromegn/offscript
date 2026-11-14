#!/usr/bin/env python3
"""Native steady-state guard, using the same paired quiet-window driver."""
from measure import P,ROOT,main
base=ROOT.parent.parent/'shared-bench/wl'
P.update({'objects-native':base/'app-objects.long.js','acorn-native':base/'tooling-acorn.long.js'})
main()
