/* harness_live: SSTV Next's live receiver (live.c, compiled in) driven single-threaded, for comparing a port event
 * for event. Its engine thread's body runs once a chunk; its digital receiver is left out; its clock is the audio's
 * (samples / fs); saved pictures and status messages are logged instead of written.
 *
 *   harness_live in.f32 fs chunk force|- nr [stop@N|reset@N|mute@N|unmute@N ...]
 *
 * Prints one line an event (SSTV_LIVE_SUMMARY set: their number, a hash over them, and those that aren't pictures): "msg <text>" (the status line; "Saved ..." left out), "save full|part <hash> <meta>"
 * (utc left out), and after every chunk whose picture changed "img <generation> <hash> <state> <mode> <vis>
 * <lines>/<total> <syncs> <clock> <offset> <snr>" (doubles as raw bits, pictures as FNV-1a hashes). */
#define _POSIX_C_SOURCE 200809L
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include <time.h>
#include "image.h"
#include "imgio.h"

struct live;
static struct live *g;
static time_t fake_time(void);
static int hsnprintf(char *s, size_t n, const char *fmt, ...);
static int hsave(const char *path, const image *img, const char *meta);
#define time(t) fake_time()
#undef snprintf
#define snprintf hsnprintf
#define img_save_png_meta hsave
#include "live.c"
#undef snprintf
#undef time

static unsigned long long fnv(const void *b, long n) { const unsigned char *p = b; unsigned long long h = 0xcbf29ce484222325ull; for (long i = 0; i < n; i++) { h ^= p[i]; h *= 0x100000001b3ull; } return h; }

/* the log: every line kept, for the summary */
static char *logbuf; static long logn, logcap, nlines;
static void emit(const char *fmt, ...)
{
    char line[4096];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    long k = (long)strlen(line);
    if (logn + k + 1 > logcap) { logcap = (logn + k + 1) * 2; logbuf = realloc(logbuf, (size_t)logcap); }
    memcpy(logbuf + logn, line, (size_t)k); logn += k; logbuf[logn++] = '\n';
    nlines++;
}
static unsigned long long bits(double d) { unsigned long long u; memcpy(&u, &d, 8); return u; }

static time_t fake_time(void) { return (time_t)floor((g->abs0 + g->n) / g->fs); }

static int hsnprintf(char *s, size_t n, const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    int r = vsnprintf(s, n, fmt, ap);
    va_end(ap);
    if (g && s == g->st.msg && strncmp(s, "Saved ", 6)) emit("msg %s", s);
    return r;
}

static int hsave(const char *path, const image *img, const char *meta)
{
    char m[1700];
    const char *u = strstr(meta, ";utc=");
    if (u) {
        const char *e = strchr(u + 1, ';');
        snprintf(m, sizeof m, "%.*s%s", (int)(u - meta), meta, e ? e : "");
    } else snprintf(m, sizeof m, "%s", meta);
    emit("save %s %016llx %s", strstr(path, "_part") ? "part" : "full", fnv(img->px, (long)img->w * img->h * 3), m);
    return 0;
}

/* the engine thread's body (live.c engine()), its digital receiver left out */
static void step(live *l, const float *x, long avail)
{
    int muted = atomic_load(&l->mute);
    int rst = atomic_exchange(&l->reset_req, 0);
    if ((muted && !l->muted_now) || rst) {
        live_status st = l->st;
        if (st.state == LIVE_RX) finish_rx(l, 2);
        rs_drop(l, 1);
        buf_trim(l, l->n);
        l->search_from = l->sync_from = 0;
        fmdemod_free(l->dm); l->dm = fmdemod_new(l->fs);
        fmdemod_free(l->dmn); l->dmn = fmdemod_new_narrow(l->fs);
        ts_free(l->ts); l->ts = ts_new(l->fs, fmdemod_delay(l->dm));
        l->abs0 = 0; l->tn = 0; l->tbase = 0;
    }
    l->muted_now = muted;
    if (muted) return;
    for (long i = 0; i < avail; i++) {
        float f = fmdemod_process(l->dm, x[i]);
        buf_append(l, f, fmdemod_process(l->dmn, x[i]));
        fskid_process(&l->fid, f);
        tone_row(l, x[i]);
    }
    live_status st = l->st;
    if (st.state == LIVE_RX && atomic_exchange(&l->stop_req, 0)) finish_rx(l, 2);
    else if (st.state == LIVE_RX) {
        if (l->n - l->last_work >= (long)(0.5 * l->fs)) { l->last_work = l->n; work_rx(l); }
    } else {
        atomic_store(&l->stop_req, 0);
        if (l->n - l->last_work >= (long)(0.1 * l->fs)) { l->last_work = l->n; work_idle(l); }
    }
}

int main(int argc, char **argv)
{
    if (argc < 6) { fprintf(stderr, "harness_live in.f32 fs chunk force|- nr [cmd@sample ...]\n"); return 1; }
    FILE *fp = fopen(argv[1], "rb");
    fseek(fp, 0, SEEK_END); long n = ftell(fp) / 4; rewind(fp);
    float *x = malloc((size_t)n * 4);
    if (fread(x, 4, (size_t)n, fp) != (size_t)n) return 1;
    fclose(fp);
    double fs = atof(argv[2]);
    long chunk = atol(argv[3]);

    /* live_new without its thread and its digital receiver */
    live *l = calloc(1, sizeof *l);
    l->fs = fs;
    l->dm = fmdemod_new(fs);
    l->dmn = fmdemod_new_narrow(fs);
    l->ndel = fmdemod_delay(l->dmn) - fmdemod_delay(l->dm);
    if (l->ndel < 0) l->ndel = 0;
    l->st.snr = NAN;
    l->own_ppm = NAN;
    l->ts = ts_new(fs, fmdemod_delay(l->dm));
    pthread_mutex_init(&l->rmx, NULL);
    pthread_mutex_init(&l->omx, NULL);
    snprintf(l->dir, sizeof l->dir, "/nonexistent");
    fskid_init(&l->fid, fs, fskid_cb, l);
    atomic_store(&l->nr, atoi(argv[5]));
    l->force = strcmp(argv[4], "-") ? sstv_mode_by_id(argv[4]) : NULL;
    g = l;

    unsigned gen = 0;
    for (long at = 0; at < n; at += chunk) {
        for (int a = 6; a < argc; a++) {
            const char *c = strchr(argv[a], '@');
            long s = atol(c + 1);
            if (s < at || s >= at + chunk) continue;
            if (!strncmp(argv[a], "stop", 4)) atomic_store(&l->stop_req, 1);
            else if (!strncmp(argv[a], "reset", 5)) atomic_store(&l->reset_req, 1);
            else if (!strncmp(argv[a], "mute", 4)) atomic_store(&l->mute, 1);
            else if (!strncmp(argv[a], "unmute", 6)) atomic_store(&l->mute, 0);
        }
        step(l, x + at, at + chunk <= n ? chunk : n - at);
        if (l->gen != gen) {
            gen = l->gen;
            live_status *st = &l->st;
            emit("img %u %016llx %d %s %d %d/%d %d %016llx %016llx %016llx", l->gen, fnv(l->img->px, (long)l->img->w * l->img->h * 3), st->state,
                   st->mode ? st->mode->id : "-", st->vis, st->lines, st->lines_total, st->syncs, bits(st->clock_ppm), bits(st->offset), bits(st->snr));
        }
    }
    if (getenv("SSTV_LIVE_SUMMARY")) {
        /* the number of lines, a hash over all of them, then the lines that aren't pictures */
        printf("%ld %016llx", nlines, fnv(logbuf, logn));
        for (char *p = logbuf, *e; p < logbuf + logn; p = e + 1) {
            e = memchr(p, '\n', (size_t)(logbuf + logn - p));
            if (strncmp(p, "img ", 4)) printf(" | %.*s", (int)(e - p), p);
        }
        printf("\n");
    } else fwrite(logbuf, 1, (size_t)logn, stdout);
    return 0;
}
