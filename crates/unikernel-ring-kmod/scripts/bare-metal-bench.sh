#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
#
# Bare-metal ring vs KVM measurement pass, run unprivileged after
#
#   sudo insmod crates/unikernel-ring-kmod/build/offscript_ring.ko devmode=0666
#   sudo sysctl kernel.perf_event_paranoid=1   # optional: count CPL0 KVM guests
#
# and before `sudo rmmod offscript_ring`. Every step logs to $OUT (default
# target/ring-bare-metal/<timestamp>) and the summary is printed at the end.
#
# Steps (STEPS selects a subset, default all):
#   stress   ring_stress_test (module stress suite)
#   micro    ring_vs_kvm_bench --pmu, --mix ilp and default, 3 runs each
#   vmm      ring_bench: JS GC stress, Wasm GC card stress, warm request loop;
#            with perf_event_paranoid <= 1 a second pass counts the KVM guest
#            alone (--kvm-pmu guest)
#   http     http_binary_streaming test timings (WarmVm), KVM and ring
#   e2e      http-backend-bench.sh: host userspace vs vm serve KVM vs ring
#   density  density_bench 100 and 300 VMs, KVM and ring
#
# Needs: build/ring_stress_test and build/ring_vs_kvm_bench (make), the guest
# ELF, target/test262/{offscript,http-bench,ring_bench,density_bench} and the
# http_binary_streaming test binary (HTTP_TEST, default newest in
# target/test262/deps).
set -uo pipefail

kmod=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$kmod/../.." && pwd)
OUT=${OUT:-$root/target/ring-bare-metal/$(date +%Y%m%d-%H%M%S)}
STEPS=${STEPS:-stress micro vmm http e2e density}
CPU=${CPU:-8}
mkdir -p "$OUT"
params=/sys/module/offscript_ring/parameters

die() { echo "bare-metal-bench: $*" >&2; exit 1; }
[ -c /dev/offscript-ring ] || die "/dev/offscript-ring missing: load offscript_ring.ko devmode=0666 first"
[ -r /dev/offscript-ring ] && [ -w /dev/offscript-ring ] || die "/dev/offscript-ring not accessible (devmode=0666?)"
want() { [[ " $STEPS " == *" $1 "* ]]; }
counters() { echo "pinned_pages=$(cat $params/pinned_pages) table_pages=$(cat $params/table_pages) vms=$(cat $params/vms)"; }
step() { echo "== $1" | tee -a "$OUT/summary.txt"; }

{
	echo "host: $(uname -r), $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2), microcode $(grep -m1 microcode /proc/cpuinfo | cut -d: -f2)"
	echo "perf_event_paranoid=$(cat /proc/sys/kernel/perf_event_paranoid) thp=$(cat /sys/kernel/mm/transparent_hugepage/enabled)"
	echo "module params: $(for p in "$params"/*; do printf '%s=%s ' "$(basename "$p")" "$(cat "$p")"; done)"
} | tee "$OUT/summary.txt"

if want stress; then
	step "ring_stress_test"
	"$kmod/build/ring_stress_test" >"$OUT/stress.log" 2>&1
	echo "exit $? | $(grep -cE '^  \[[a-z_0-9]+\] ok' "$OUT/stress.log") tests ok | $(grep -iE 'fail|skipped' "$OUT/stress.log" | tr '\n' ' ')" | tee -a "$OUT/summary.txt"
	echo "after: $(counters)" | tee -a "$OUT/summary.txt"
fi

if want micro; then
	step "ring_vs_kvm_bench (taskset -c $CPU, 3 runs per mix)"
	# Unprivileged counters see only CPL3: run the KVM guest at CPL3 then.
	cpl3=; [ "$(cat /proc/sys/kernel/perf_event_paranoid)" -ge 2 ] && cpl3=--kvm-cpl3
	for mix in ilp default; do
		for run in 1 2 3; do
			taskset -c "$CPU" "$kmod/build/ring_vs_kvm_bench" --pmu --mix "$mix" $cpl3 \
				>"$OUT/micro-$mix-$run.log" 2>&1
		done
		echo "-- mix $mix (run 1; all runs in micro-$mix-*.log)" | tee -a "$OUT/summary.txt"
		grep -E "round trip|op-cache workload|pmu:|MISMATCH|errors" "$OUT/micro-$mix-1.log" | tee -a "$OUT/summary.txt"
	done
fi

if want vmm; then
	step "ring_bench (taskset -c $CPU, 5 rounds)"
	taskset -c "$CPU" "$root/target/test262/ring_bench" --rounds 5 >"$OUT/ring_bench.log" 2>&1
	echo "exit $?" >>"$OUT/ring_bench.log"
	grep -E "^ring_bench|^(js_graph|card|warm|reset)|exit" "$OUT/ring_bench.log" | tee -a "$OUT/summary.txt"
	if [ "$(cat /proc/sys/kernel/perf_event_paranoid)" -le 1 ]; then
		taskset -c "$CPU" "$root/target/test262/ring_bench" --rounds 5 --kvm-pmu guest \
			>"$OUT/ring_bench-guest.log" 2>&1
		echo "exit $?" >>"$OUT/ring_bench-guest.log"
		grep -E "^ring_bench|^(js_graph|card|warm|reset)|exit" "$OUT/ring_bench-guest.log" | tee -a "$OUT/summary.txt"
	fi
fi

if want http; then
	step "http_binary_streaming (WarmVm), KVM vs ring"
	test_bin=${HTTP_TEST:-$(ls -t "$root"/target/test262/deps/http_binary_streaming-* 2>/dev/null | grep -v '\.d$' | head -1)}
	# The test links a split-unit compiler with rustc unless one is prebuilt.
	dw2=${OFFSCRIPT_DW2_COMPILER:-$root/target/ring-qemu/dw2_compile}
	[ -x "$dw2" ] && export OFFSCRIPT_DW2_COMPILER=$dw2
	for backend in kvm ring; do
		OFFSCRIPT_UNIKERNEL_BACKEND=$backend taskset -c "$CPU,$((CPU + 1))" "$test_bin" --test-threads=1 --nocapture \
			>"$OUT/http-$backend.log" 2>&1
		echo "-- $backend: $(grep -E '^test result' "$OUT/http-$backend.log")" | tee -a "$OUT/summary.txt"
		grep -E "binary|Response.json|SPSC|fetch turn|timer turn" "$OUT/http-$backend.log" | grep -v '^test ' | tee -a "$OUT/summary.txt"
	done
fi

if want e2e; then
	step "HTTP end to end (examples/http/ssr.js /ssr?category=compute)"
	"$kmod/scripts/http-backend-bench.sh" "$root/examples/http/ssr.js" "/ssr?category=compute" 1 4 \
		>"$OUT/e2e.log" 2>&1
	grep -v '^{' "$OUT/e2e.log" | tee -a "$OUT/summary.txt"
fi

if want density; then
	step "density_bench (VMs workers turns)"
	for cfg in "100 4 4" "300 8 4"; do
		for backend in kvm ring; do
			log="$OUT/density-${cfg// /_}-$backend.log"
			OFFSCRIPT_UNIKERNEL_BACKEND=$backend "$root/target/test262/density_bench" $cfg >"$log" 2>&1
			echo "-- $cfg $backend: exit $?" | tee -a "$OUT/summary.txt"
			grep -E "Setup complete|Idle warm|All turns|Warm steady|Latency|Post-|swap p50" "$log" | tee -a "$OUT/summary.txt"
		done
	done
fi

step "module counters (all must be 0 before rmmod)"
counters | tee -a "$OUT/summary.txt"
echo "logs: $OUT" | tee -a "$OUT/summary.txt"
echo "next: sudo dmesg | grep -iE 'offscript_ring|WARNING|BUG|Oops'; sudo rmmod offscript_ring" | tee -a "$OUT/summary.txt"
