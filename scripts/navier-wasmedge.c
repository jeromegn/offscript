// Small C embedding host for the existing Ferroscript Navier Wasm binary.
// The Python driver supplies lossless snapshots and records artifact identity.
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wasmedge/wasmedge.h>

typedef struct {
  WasmEdge_VMContext *vm;
  WasmEdge_ModuleInstanceContext *imports[3];
  WasmEdge_ExecutorContext *executor;
  const WasmEdge_FunctionInstanceContext *step, *inspect;
  double load_ms, startup_ms, setup_ms;
} Host;

static void fail(const char *message) {
  fprintf(stderr, "%s\n", message);
  exit(1);
}
static void check(WasmEdge_Result result, const char *operation) {
  if (!WasmEdge_ResultOK(result)) {
    fprintf(stderr, "%s: %s\n", operation, WasmEdge_ResultGetMessage(result));
    exit(1);
  }
}
static double now_ms(void) {
  struct timespec t;
  if (clock_gettime(CLOCK_MONOTONIC, &t))
    fail("clock_gettime failed");
  return (double)t.tv_sec * 1000.0 + (double)t.tv_nsec / 1000000.0;
}
static WasmEdge_Result unexpected(void *data,
                                  const WasmEdge_CallingFrameContext *frame,
                                  const WasmEdge_Value *in,
                                  WasmEdge_Value *out) {
  (void)frame;
  (void)in;
  (void)out;
  fprintf(stderr, "Unexpected host call: %s\n", (const char *)data);
  return WasmEdge_Result_Fail;
}
static WasmEdge_Result poll_empty(void *data,
                                  const WasmEdge_CallingFrameContext *frame,
                                  const WasmEdge_Value *in,
                                  WasmEdge_Value *out) {
  if (WasmEdge_ValueGetI32(in[1]) != 0)
    return unexpected(data, frame, in, out);
  return WasmEdge_Result_Success;
}
static WasmEdge_ModuleInstanceContext *import_module(const char *name) {
  WasmEdge_String s = WasmEdge_StringCreateByCString(name);
  WasmEdge_ModuleInstanceContext *m = WasmEdge_ModuleInstanceCreate(s);
  WasmEdge_StringDelete(s);
  if (!m)
    fail("Creating import module failed");
  return m;
}
static void add_function(WasmEdge_ModuleInstanceContext *module,
                         const char *name, WasmEdge_ValType *params,
                         uint32_t nparams, WasmEdge_ValType *results,
                         uint32_t nresults, WasmEdge_HostFunc_t callback) {
  WasmEdge_FunctionTypeContext *type =
      WasmEdge_FunctionTypeCreate(params, nparams, results, nresults);
  if (!type)
    fail("Creating import type failed");
  WasmEdge_FunctionInstanceContext *fn =
      WasmEdge_FunctionInstanceCreate(type, callback, (void *)name, 0);
  WasmEdge_FunctionTypeDelete(type);
  if (!fn)
    fail("Creating import function failed");
  WasmEdge_String s = WasmEdge_StringCreateByCString(name);
  check(WasmEdge_ModuleInstanceAddFunction(module, s, fn), "add import");
  WasmEdge_StringDelete(s);
}
static const WasmEdge_FunctionInstanceContext *find_function(Host *host,
                                                             const char *name) {
  WasmEdge_String s = WasmEdge_StringCreateByCString(name);
  const WasmEdge_FunctionInstanceContext *fn =
      WasmEdge_ModuleInstanceFindFunction(WasmEdge_VMGetActiveModule(host->vm),
                                          s);
  WasmEdge_StringDelete(s);
  if (!fn)
    fail(name);
  return fn;
}
static Host initialize(const char *path, enum WasmEdge_RunMode mode) {
  Host h = {0};
  double start = now_ms();
  WasmEdge_ConfigureContext *config = WasmEdge_ConfigureCreate();
  if (!config)
    fail("Creating configuration failed");
  WasmEdge_ConfigureSetRunMode(config, mode);
  h.vm = WasmEdge_VMCreate(config, NULL);
  WasmEdge_ConfigureDelete(config);
  if (!h.vm)
    fail("Creating VM failed");
  h.imports[0] = import_module("wasi_snapshot_preview1");
  h.imports[1] = import_module("wasi:io/poll@0.2.1");
  h.imports[2] = import_module("wasi:clocks/monotonic-clock@0.2.1");
  WasmEdge_ValType i32s[4] = {
      WasmEdge_ValTypeGenI32(), WasmEdge_ValTypeGenI32(),
      WasmEdge_ValTypeGenI32(), WasmEdge_ValTypeGenI32()};
  WasmEdge_ValType i64 = WasmEdge_ValTypeGenI64();
  add_function(h.imports[0], "fd_write", i32s, 4, i32s, 1, unexpected);
  add_function(h.imports[0], "proc_exit", i32s, 1, NULL, 0, unexpected);
  add_function(h.imports[1], "poll", i32s, 3, NULL, 0, poll_empty);
  add_function(h.imports[2], "subscribe-duration", &i64, 1, i32s, 1,
               unexpected);
  for (int i = 0; i < 3; ++i)
    check(WasmEdge_VMRegisterModuleFromImport(h.vm, h.imports[i]),
          "register imports");
  check(WasmEdge_VMLoadWasmFromFile(h.vm, path), "load module");
  check(WasmEdge_VMValidate(h.vm), "validate module");
  h.load_ms = now_ms() - start;
  start = now_ms();
  check(WasmEdge_VMInstantiate(h.vm), "instantiate module");
  h.executor = WasmEdge_VMGetExecutorContext(h.vm);
  WasmEdge_Value result;
  check(WasmEdge_ExecutorInvoke(h.executor,
                                find_function(&h, "wasi:cli/run@0.2.1#run"),
                                NULL, 0, &result, 1),
        "startup");
  if (WasmEdge_ValueGetI32(result) != 0)
    fail("Nonzero startup result");
  double setup_start = now_ms();
  check(WasmEdge_ExecutorInvoke(h.executor,
                                find_function(&h, "ferroscript.setup"), NULL, 0,
                                NULL, 0),
        "setup");
  h.setup_ms = now_ms() - setup_start;
  h.startup_ms = now_ms() - start;
  h.step = find_function(&h, "ferroscript.benchmark");
  h.inspect = find_function(&h, "ferroscript.inspect");
  return h;
}
static void destroy(Host *h) {
  WasmEdge_VMDelete(h->vm);
  for (int i = 0; i < 3; ++i)
    WasmEdge_ModuleInstanceDelete(h->imports[i]);
}
static double invoke(Host *h, const WasmEdge_FunctionInstanceContext *fn,
                     double arg) {
  WasmEdge_Value input = WasmEdge_ValueGenF64(arg), output;
  check(WasmEdge_ExecutorInvoke(h->executor, fn, &input, 1, &output, 1),
        "invoke");
  return WasmEdge_ValueGetF64(output);
}
static void valid(double result) {
  if (result != 0.0)
    fail("Navier checksum failed");
}
static uint64_t read_le(FILE *file, unsigned count) {
  unsigned char b[8];
  if (count > 8 || fread(b, 1, count, file) != count)
    fail("Truncated snapshots");
  uint64_t value = 0;
  for (unsigned i = 0; i < count; ++i)
    value |= (uint64_t)b[i] << (i * 8);
  return value;
}
static void validate(const char *module, const char *snapshots,
                     enum WasmEdge_RunMode mode) {
  FILE *file = fopen(snapshots, "rb");
  if (!file)
    fail("Cannot open snapshots");
  char magic[8];
  if (fread(magic, 1, 8, file) != 8 || memcmp(magic, "NSSTATE1", 8))
    fail("Invalid snapshots");
  if (read_le(file, 4) != 3 || read_le(file, 4) != 101404)
    fail("Incomplete snapshots");
  Host h = initialize(module, mode);
  const unsigned expected_frames[3] = {1, 15, 30};
  unsigned frame = 0;
  for (unsigned snapshot = 0; snapshot < 3; ++snapshot) {
    unsigned end = (unsigned)read_le(file, 4);
    if (end != expected_frames[snapshot])
      fail("Unexpected snapshot frames");
    while (frame < end) {
      valid(invoke(&h, h.step, 0));
      ++frame;
    }
    for (unsigned i = 0; i < 101404; ++i) {
      uint64_t expected = read_le(file, 8), actual;
      double value = invoke(&h, h.inspect, (double)i);
      memcpy(&actual, &value, 8);
      if (expected != actual) {
        fprintf(stderr,
                "Mismatch at frame %u, cell %u: expected %016" PRIx64
                ", got %016" PRIx64 "\n",
                frame, i, expected, actual);
        exit(1);
      }
    }
  }
  if (fgetc(file) != EOF || ferror(file))
    fail("Trailing or unreadable snapshot data");
  fclose(file);
  destroy(&h);
}
static unsigned count(const char *text, int zero_ok) {
  errno = 0;
  char *end;
  unsigned long value = strtoul(text, &end, 10);
  if (errno || *end || !*text || value > 1000000 || (!zero_ok && value == 0))
    fail("Invalid measurement count");
  return (unsigned)value;
}
static int compare(const void *a, const void *b) {
  double x = *(const double *)a, y = *(const double *)b;
  return (x > y) - (x < y);
}
int main(int argc, char **argv) {
  if (argc != 7)
    fail("usage: navier-wasmedge module snapshots.bin aot|interpreter warmups "
         "samples batch");
  enum WasmEdge_RunMode mode;
  if (!strcmp(argv[3], "aot"))
    mode = WasmEdge_RunMode_AOT;
  else if (!strcmp(argv[3], "interpreter"))
    mode = WasmEdge_RunMode_Interpreter;
  else {
    fail("Unknown execution mode");
    return 1;
  }
  unsigned warmups = count(argv[4], 1), samples = count(argv[5], 0),
           batch = count(argv[6], 0);
  WasmEdge_LogSetErrorLevel();
  validate(argv[1], argv[2], mode);
  Host h = initialize(argv[1], mode);
  for (unsigned i = 0; i < warmups; ++i)
    valid(invoke(&h, h.step, 0));
  double *times = calloc(samples, sizeof(double)),
         *sorted = calloc(samples, sizeof(double));
  double *results = calloc(batch, sizeof(double));
  if (!times || !sorted || !results)
    fail("Host allocation failed");
  for (unsigned s = 0; s < samples; ++s) {
    double start = now_ms();
    for (unsigned i = 0; i < batch; ++i)
      results[i] = invoke(&h, h.step, 0);
    times[s] = (now_ms() - start) / batch;
    for (unsigned i = 0; i < batch; ++i)
      valid(results[i]);
  }
  memcpy(sorted, times, samples * sizeof(double));
  qsort(sorted, samples, sizeof(double), compare);
  printf("{\"engine\":\"WasmEdge %s\",\"mode\":\"%s\",\"warmup_runs\":%u,"
         "\"calls_per_sample\":%u,\"load_ms\":%.9f,\"startup_ms\":%.9f,"
         "\"setup_ms\":%.9f,\"median_ms\":%.9f,\"samples_ms\":[",
         WasmEdge_VersionGet(), argv[3], warmups, batch, h.load_ms,
         h.startup_ms, h.setup_ms, sorted[samples / 2]);
  for (unsigned i = 0; i < samples; ++i)
    printf("%s%.9f", i ? "," : "", times[i]);
  printf("],\"validation\":{\"frames\":[1,15,30],\"cells\":304212,\"exact_"
         "bits\":true,\"checksum\":77}}\n");
  free(times);
  free(sorted);
  free(results);
  destroy(&h);
  return 0;
}
