// A minimal embedding of QuickJS-NG for the benchmark harness, linked like
// Bowser's page engine (guest/page-quickjs/runtime.c in the Bowser checkout):
// the same sources, flags, shim and libc, but only what a script run needs:
// `print`, evaluation as a classic script and the pending-job loop.
#include "quickjs.h"
#include <stdlib.h>
#include <string.h>

__attribute__((import_module("env"), import_name("bench_print")))
extern void bench_print(const char *text, int length);

static JSValue js_print(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    for (int i = 0; i < argc; i++) {
        size_t length;
        const char *text = JS_ToCStringLen(ctx, &length, argv[i]);
        if (!text) return JS_EXCEPTION;
        if (i) bench_print(" ", 1);
        bench_print(text, (int)length);
        JS_FreeCString(ctx, text);
    }
    bench_print("\n", 1);
    return JS_UNDEFINED;
}

static void report(JSContext *ctx) {
    JSValue exception = JS_GetException(ctx);
    const char *text = JS_ToCString(ctx, exception);
    bench_print("Uncaught ", 9);
    if (text) { bench_print(text, (int)strlen(text)); JS_FreeCString(ctx, text); }
    JSValue stack = JS_GetPropertyStr(ctx, exception, "stack");
    if (JS_IsString(stack)) {
        const char *s = JS_ToCString(ctx, stack);
        if (s) { bench_print("\n", 1); bench_print(s, (int)strlen(s)); JS_FreeCString(ctx, s); }
    }
    JS_FreeValue(ctx, stack);
    JS_FreeValue(ctx, exception);
    bench_print("\n", 1);
}

__attribute__((export_name("bench_alloc")))
void *bench_alloc(int length) { return malloc((size_t)length); }

// Returns 0 on success, 1 on an uncaught exception.
__attribute__((export_name("bench_run")))
int bench_run(const char *source, int length) {
    JSRuntime *runtime = JS_NewRuntime();
    JS_SetMaxStackSize(runtime, 0);
    JSContext *ctx = JS_NewContext(runtime);
    JSValue global = JS_GetGlobalObject(ctx);
    JS_SetPropertyStr(ctx, global, "print", JS_NewCFunction(ctx, js_print, "print", 1));
    JS_FreeValue(ctx, global);
    JSValue result = JS_Eval(ctx, source, (size_t)length, "bench.js", JS_EVAL_TYPE_GLOBAL);
    if (JS_IsException(result)) { report(ctx); return 1; }
    JS_FreeValue(ctx, result);
    for (;;) {
        JSContext *job_ctx;
        int status = JS_ExecutePendingJob(runtime, &job_ctx);
        if (status < 0) { report(job_ctx); return 1; }
        if (status == 0) break;
    }
    return 0;
}
