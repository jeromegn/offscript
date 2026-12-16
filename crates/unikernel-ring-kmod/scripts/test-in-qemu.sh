#!/usr/bin/env bash
# Build offscript_ring.ko and its tests, boot the Linux 7.3.8 bzImage under
# QEMU/KVM with a throwaway initramfs, load the module, run the stress suite,
# unload the module and check the kernel log. Never touches the host kernel.
#
#   scripts/test-in-qemu.sh                      # full stress suite
#   RINGTEST="/ring_stress_test regs paging" scripts/test-in-qemu.sh
#   RINGBENCH="/ring_vs_kvm_bench --op-iters 20000" scripts/test-in-qemu.sh
#   KVM_OFF=1 ...                                # TCG instead of KVM (slow)
#   OFFSCRIPT_RING_CPU=max,-la57 ...             # override -cpu
#   GUEST_ENV="RING_DEBUG=1" ...                 # environment for the tests
#   EXTRA_FILES="/abs/bin /abs/dir" RINGTEST="/abs/bin args" MEM=8G ...
#                                                # run other programs (e.g. VMM
#                                                # tests) against the module
#
# Exit status 0 only if QEMU printed "QEMU_TEST_RESULT: PASS".
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
KERNEL=${KERNEL:-/nix/store/mc22wc91zaymdgilylqm57qf088x34y6-linux-7.3.8/bzImage}
QEMU=${QEMU:-qemu-system-x86_64}
OUT=${OUT:-$HERE/build}
SMP=${SMP:-4}
MEM=${MEM:-2G}
TIMEOUT=${TIMEOUT:-900}
RINGTEST=${RINGTEST:-/ring_stress_test}
RINGBENCH=${RINGBENCH:-}
export PATH=/nix/store/07cyn5i8qazrk1cf27qvqnxq2lkp7ycb-gnumake-4.4.1/bin:$PATH

make -s -C "$HERE" OUT="$OUT" all >/dev/null

stage=$(mktemp -d "${TMPDIR:-/tmp}/offscript-ring-initramfs.XXXXXX")
cleanup() { rm -rf "$stage"; }
trap cleanup EXIT
mkdir -p "$stage"/{proc,sys,dev,tmp}
cp "$OUT/offscript_ring.ko" "$OUT/ring_stress_test" "$OUT/ring_vs_kvm_bench" "$stage/"
cp "$OUT/qemu_init" "$stage/init"

# Dynamic binaries: copy the interpreter and every library it resolves, at the
# same absolute paths, so RUNPATH entries resolve inside the VM.
copy_runtime() {
	local bin=$1 interp lib
	# Not every staged file is an ELF (sources, .wasm): readelf fails on those.
	interp=$( (readelf -l "$bin" 2>/dev/null || true) | sed -n 's/.*interpreter: \(.*\)\]/\1/p')
	[ -n "$interp" ] || return 0
	for lib in "$interp" $("$interp" --list "$bin" | sed -n 's/.*=> \(\/[^ ]*\) .*/\1/p'); do
		[ -e "$stage$lib" ] && continue
		mkdir -p "$stage$(dirname "$lib")"
		cp -L "$lib" "$stage$lib"
	done
}
# EXTRA_FILES: absolute paths (files or directories) staged at the same path.
for f in ${EXTRA_FILES:-}; do
	mkdir -p "$stage$(dirname "$f")"
	cp -aL "$f" "$stage$f"
	if [ -f "$f" ]; then
		copy_runtime "$f"
	fi
done
for bin in "$stage/init" "$stage/ring_stress_test" "$stage/ring_vs_kvm_bench"; do
	copy_runtime "$bin"
done

(cd "$stage" && find . -print0 | cpio --null -o -H newc --quiet) | gzip -1 >"$stage.cpio.gz"
trap 'rm -rf "$stage" "$stage.cpio.gz"' EXIT

accel=(-enable-kvm -cpu "${OFFSCRIPT_RING_CPU:-host}")
if [ -n "${KVM_OFF:-}" ]; then
	accel=(-accel tcg -cpu "${OFFSCRIPT_RING_CPU:-max,-la57}")
fi

log="$OUT/qemu-$(date +%Y%m%d-%H%M%S).log"
append="console=ttyS0 panic=-1 oops=panic loglevel=7 ringtest=\"$RINGTEST\""
[ -n "$RINGBENCH" ] && append="$append ringbench=\"$RINGBENCH\""
# Extra NAME=value words become environment variables of /init and the tests.
[ -n "${GUEST_ENV:-}" ] && append="$append $GUEST_ENV"
echo "test-in-qemu: booting $KERNEL (smp=$SMP mem=$MEM), log: $log"
set +e
timeout "$TIMEOUT" "$QEMU" "${accel[@]}" -smp "$SMP" -m "$MEM" -nographic -no-reboot \
	-kernel "$KERNEL" -initrd "$stage.cpio.gz" -append "$append" \
	-nodefaults -serial stdio -device isa-debug-exit 2>&1 | tee "$log"
status=${PIPESTATUS[0]}
set -e
if grep -q "QEMU_TEST_RESULT: PASS" "$log"; then
	echo "test-in-qemu: PASS"
	exit 0
fi
echo "test-in-qemu: FAIL (qemu status $status, see $log)"
exit 1
