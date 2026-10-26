#!/usr/bin/env python3
"""Guest stack samples for a saved one-frame Navier module; separate from timing.

Uses the existing profile CLI's 1ms epoch samples. These have function-entry/
loop safe-point bias and exclude native GC frames; they are not CPU percentages.
"""
import argparse
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("module", type=Path, help="plain/program.wat from probe-zoo-navier.py")
    parser.add_argument("--profile", type=Path, default=ROOT / "target/release/profile")
    parser.add_argument("--frames", type=int, default=20)
    parser.add_argument("--output", type=Path, default=ROOT / "target/navier-runtime-profile")
    args = parser.parse_args()
    if args.frames < 1:
        parser.error("frames must be positive")
    wat = args.module.read_text()
    assert "$probe_" not in wat, "Use the uninstrumented module"
    assert "(func $runNavierStokes-1\n" in wat
    assert '"ferroscript.benchmark"' not in wat
    # The one-frame driver performs setup during startup. Each profile call
    # advances the same state; the original frame-15 checksum still executes.
    wrapper = '''
  (func $fs_profile_navier (param f64) (result f64)
    global.get $global_scope
    ref.cast (ref $Scope)
    ref.null any
    call $create_arguments_0
    ref.null any
    call $runNavierStokes-1
    drop
    f64.const 0)
  (export "ferroscript.benchmark" (func $fs_profile_navier))
'''
    position = wat.rindex(")")
    args.output.mkdir(parents=True, exist_ok=True)
    path = args.output / "profile.wat"
    path.write_text(wat[:position] + wrapper + wat[position:])
    result = subprocess.run([str(args.profile.resolve()), str(path), "0", str(args.frames)],
                            capture_output=True, text=True, timeout=300)
    (args.output / "stdout").write_text(result.stdout)
    (args.output / "stderr").write_text(result.stderr)
    print(result.stderr, end="")
    if result.returncode:
        raise RuntimeError("Profiling failed")


if __name__ == "__main__":
    main()
