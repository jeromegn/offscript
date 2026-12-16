#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
#
# End-to-end HTTP comparison of one app served by host userspace
# `offscript serve`, `offscript vm serve` on KVM and `offscript vm serve` on
# /dev/offscript-ring.
#
#   http-backend-bench.sh [APP] [PATH] [WORKERS...]
#
# Defaults: examples/http/ssr.js, /ssr?category=compute, workers 1 and 4.
# Environment:
#   MODES        modes to run (default "host kvm ring")
#   SECONDS_RUN  load duration per run (default 5)
#   CONCURRENCY  clients per worker (default 8)
#   RUNS         repetitions per configuration (default 3)
#   SERVER_CPUS  taskset list for the server (default 12-15)
#   CLIENT_CPUS  taskset list for http-bench (default 6-11: the other CCD, and
#                not SMT siblings of the server's cores)
#   VM_CACHE_DIR `vm serve --cache-dir`, prewarmed first (default
#                target/ring-bench-cache: a stale ~/.cache engine built by an
#                older tree fails at the first lazy engine call)
#
# Needs target/test262/offscript built with --features unikernel-vm,http and
# target/test262/http-bench. Prints one JSON line per run (req/s, latency,
# server RSS/PSS after the run) and a median summary per configuration.
set -euo pipefail

root=$(cd "$(dirname "$0")/../../.." && pwd)
app=${1:-$root/examples/http/ssr.js}
path=${2:-/ssr?category=compute}
shift $(( $# > 2 ? 2 : $# )) || true
workers=("$@")
[ ${#workers[@]} -gt 0 ] || workers=(1 4)
modes=${MODES:-host kvm ring}
secs=${SECONDS_RUN:-5}
conc=${CONCURRENCY:-8}
runs=${RUNS:-3}
server_cpus=${SERVER_CPUS:-12-15}
client_cpus=${CLIENT_CPUS:-6-11}
cli=$root/target/test262/offscript
bench=$root/target/test262/http-bench
port=$((18000 + RANDOM % 2000))
vm_cache=${VM_CACHE_DIR:-$root/target/ring-bench-cache}
mkdir -p "$vm_cache"
"$cli" vm prewarm --cache-dir "$vm_cache" >/dev/null

server_pid=
cleanup() { [ -n "$server_pid" ] && kill "$server_pid" 2>/dev/null; wait 2>/dev/null || true; }
trap cleanup EXIT

start_server() { # mode workers
	local mode=$1 n=$2 log
	log=$(mktemp)
	case $mode in
	host) taskset -c "$server_cpus" "$cli" serve "$app" --listen 127.0.0.1:$port --workers "$n" >"$log" 2>&1 & ;;
	kvm | ring)
		OFFSCRIPT_UNIKERNEL_BACKEND=$mode taskset -c "$server_cpus" \
			"$cli" vm serve "$app" --listen 127.0.0.1:$port --workers "$n" --cache-dir "$vm_cache" >"$log" 2>&1 & ;;
	esac
	server_pid=$!
	for _ in $(seq 1 600); do
		grep -q "Listening\|listening" "$log" 2>/dev/null && break
		kill -0 "$server_pid" 2>/dev/null || { cat "$log" >&2; return 1; }
		sleep 0.1
	done
	rm -f "$log"
}

mem_kib() { # pid -> "rss pss" (KiB) summed over the process
	awk '/^Rss:/{r=$2} /^Pss:/{p=$2} END{print r+0, p+0}' "/proc/$1/smaps_rollup" 2>/dev/null || echo "0 0"
}

declare -A summary
for n in "${workers[@]}"; do
	for mode in $modes; do
		if [ "$mode" = ring ] && [ ! -e /dev/offscript-ring ]; then
			echo "# skip ring: /dev/offscript-ring not present" >&2
			continue
		fi
		rps=() p50=() p99=() rss=() pss=()
		for run in $(seq 1 "$runs"); do
			start_server "$mode" "$n"
			out=$(taskset -c "$client_cpus" "$bench" "http://127.0.0.1:$port" "$path" "$secs" $((conc * n)))
			read -r r p < <(mem_kib "$server_pid")
			kill "$server_pid"; wait "$server_pid" 2>/dev/null || true; server_pid=
			echo "{\"mode\":\"$mode\",\"workers\":$n,\"run\":$run,\"server_rss_kib\":$r,\"server_pss_kib\":$p,\"bench\":$out}"
			rps+=("$(sed -n 's/.*"requests_per_second":\([0-9.]*\).*/\1/p' <<<"$out")")
			p50+=("$(sed -n 's/.*"p50":\([0-9.e-]*\).*/\1/p' <<<"$out")")
			p99+=("$(sed -n 's/.*"p99":\([0-9.e-]*\).*/\1/p' <<<"$out")")
			rss+=("$r") pss+=("$p")
		done
		med() { printf '%s\n' "$@" | sort -g | awk '{a[NR]=$1} END{print a[int((NR+1)/2)]}'; }
		summary["$n $mode"]=$(printf '%-5s workers=%s  req/s %10.0f  p50 %7.3f ms  p99 %7.3f ms  RSS %7d KiB  PSS %7d KiB' \
			"$mode" "$n" "$(med "${rps[@]}")" "$(med "${p50[@]}")" "$(med "${p99[@]}")" "$(med "${rss[@]}")" "$(med "${pss[@]}")")
	done
done

echo "# medians of $runs runs: $app $path, ${secs}s, $conc clients/worker, server cpus $server_cpus"
for n in "${workers[@]}"; do
	for mode in $modes; do
		[ -n "${summary["$n $mode"]:-}" ] && echo "${summary["$n $mode"]}"
	done
done
