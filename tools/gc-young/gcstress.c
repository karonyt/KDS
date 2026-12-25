// 掃除の試験台: gcstress <台本.js> <young バイト（0=世代なし）> [種] [回数] [追加の数…]
// 台本へ渡す物: gc()=全部の掃除・stats()=[物の数, 形の数, 関数の数, 文字列の数, malloc の数]・gcstat()=掃除の回数と時間・args
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include "quickjs.h"

static JSValue f_print(JSContext *ctx, JSValueConst t, int argc, JSValueConst *argv) {
    for (int i = 0; i < argc; i++) { const char *s = JS_ToCString(ctx, argv[i]); if (!s) return JS_EXCEPTION; printf("%s%s", i ? " " : "", s); JS_FreeCString(ctx, s); }
    printf("\n"); fflush(stdout); return JS_UNDEFINED;
}
static JSValue f_gc(JSContext *ctx, JSValueConst t, int argc, JSValueConst *argv) { JS_RunGC(JS_GetRuntime(ctx)); return JS_UNDEFINED; }
static JSValue f_stats(JSContext *ctx, JSValueConst t, int argc, JSValueConst *argv) {
    JSMemoryUsage m; JS_ComputeMemoryUsage(JS_GetRuntime(ctx), &m);
    JSValue a = JS_NewArray(ctx); int64_t v[] = { m.obj_count, m.shape_count, m.js_func_count, m.str_count, m.malloc_count, m.malloc_size };
    for (int i = 0; i < 6; i++) JS_SetPropertyUint32(ctx, a, i, JS_NewFloat64(ctx, (double)v[i]));
    return a;
}
static JSValue f_gcstat(JSContext *ctx, JSValueConst t, int argc, JSValueConst *argv) {
    char b[300];
#ifdef HAVE_YOUNG
    JSGCStats s; JS_TakeGCStats(JS_GetRuntime(ctx), &s);
    snprintf(b, sizeof b, "小 %llu 回 平均 %.2f 最大 %.2f ms / 大 %llu 回 平均 %.1f 最大 %.1f ms / 最後に残した物 %llu", (unsigned long long)s.young_count, s.young_count ? s.young_ns / 1e6 / s.young_count : 0, s.young_max_ns / 1e6,
        (unsigned long long)s.full_count, s.full_count ? s.full_ns / 1e6 / s.full_count : 0, s.full_max_ns / 1e6, (unsigned long long)s.last_kept);
#else
    snprintf(b, sizeof b, "（元のまま）");
#endif
    return JS_NewString(ctx, b);
}
static int jobs(JSRuntime *rt) {
    JSContext *c; int n = 0, r;
    while ((r = JS_ExecutePendingJob(rt, &c)) != 0) {
        if (r < 0) { JSValue e = JS_GetException(c); const char *s = JS_ToCString(c, e); printf("仕事の誤り: %s\n", s ? s : "?"); JS_FreeCString(c, s); JS_FreeValue(c, e); }
        n++;
    }
    return n;
}
static JSValue f_jobs(JSContext *ctx, JSValueConst t, int argc, JSValueConst *argv) { return JS_NewInt32(ctx, jobs(JS_GetRuntime(ctx))); }

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    FILE *f = fopen(argv[1], "rb"); if (!f) { perror(argv[1]); return 2; }
    fseek(f, 0, SEEK_END); long n = ftell(f); rewind(f);
    char *src = malloc(n + 1); if (fread(src, 1, n, f) != (size_t)n) return 2; src[n] = 0; fclose(f);
    JSRuntime *rt = JS_NewRuntime();
    JS_SetMaxStackSize(rt, 8 << 20);
#ifdef HAVE_YOUNG
    JS_SetGCYoungSize(rt, strtoull(argv[2], NULL, 0));
#endif
    JSContext *ctx = JS_NewContext(rt);
    JSValue g = JS_GetGlobalObject(ctx);
    JS_SetPropertyStr(ctx, g, "print", JS_NewCFunction(ctx, f_print, "print", 1));
    JS_SetPropertyStr(ctx, g, "gc", JS_NewCFunction(ctx, f_gc, "gc", 0));
    JS_SetPropertyStr(ctx, g, "stats", JS_NewCFunction(ctx, f_stats, "stats", 0));
    JS_SetPropertyStr(ctx, g, "gcstat", JS_NewCFunction(ctx, f_gcstat, "gcstat", 0));
    JS_SetPropertyStr(ctx, g, "jobs", JS_NewCFunction(ctx, f_jobs, "jobs", 0));
    JSValue a = JS_NewArray(ctx);
    for (int i = 3; i < argc; i++) JS_SetPropertyUint32(ctx, a, i - 3, JS_NewFloat64(ctx, atof(argv[i])));
    JS_SetPropertyStr(ctx, g, "args", a);
    JS_FreeValue(ctx, g);
    int bad = 0;
    JSValue r = JS_Eval(ctx, src, n, argv[1], JS_EVAL_TYPE_GLOBAL);
    if (JS_IsException(r)) {
        JSValue e = JS_GetException(ctx); const char *s = JS_ToCString(ctx, e); printf("誤り: %s\n", s ? s : "?"); JS_FreeCString(ctx, s);
        JSValue st = JS_GetPropertyStr(ctx, e, "stack"); s = JS_ToCString(ctx, st); printf("%s\n", s ? s : ""); JS_FreeCString(ctx, s); JS_FreeValue(ctx, st); JS_FreeValue(ctx, e); bad = 1;
    }
    JS_FreeValue(ctx, r);
    jobs(rt);
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt); // 残りがあれば assert で落ちる
    free(src);
    printf(bad ? "終わり NG\n" : "終わり OK\n");
    return bad;
}
