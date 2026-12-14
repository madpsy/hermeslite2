/* harness: raw float/RGB in and out of SSTV-Next's analog code, for comparing a port bit for bit */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include "sstv.h"
#include "image.h"
#include "tx.h"
#include "demod.h"
#include "rx.h"
#include "tones.h"
#include "fskid.h"
#include "imgio.h"

static void *slurp(const char *p, long *n) { FILE *f = fopen(p, "rb"); fseek(f, 0, SEEK_END); *n = ftell(f); rewind(f); void *b = malloc(*n); fread(b, 1, *n, f); fclose(f); return b; }
static void dump(const char *p, const void *b, long n) { FILE *f = fopen(p, "wb"); fwrite(b, 1, n, f); fclose(f); }
static unsigned long long fnv(const void *b, long n) { const unsigned char *p = b; unsigned long long h = 0xcbf29ce484222325ull; for (long i = 0; i < n; i++) { h ^= p[i]; h *= 0x100000001b3ull; } return h; }
static unsigned long long bits(double d) { unsigned long long u; memcpy(&u, &d, 8); return u; }

static int nheard;
static void heard(void *user, const char *call) { printf("%s%s@%ld", nheard++ ? " " : "", call, ((fskid_rx *)user)->n); }

/* the test picture: the same integer formula in the port's tests */
static image *testpic(int w, int h)
{
    image *im = image_new(w, h);
    for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) {
        unsigned char *p = im->px + (y * w + x) * 3;
        p[0] = (unsigned char)(x * 255 / (w - 1));
        p[1] = (unsigned char)(y * 255 / (h - 1));
        p[2] = (unsigned char)(((x / 16 + y / 16) & 1) ? 230 : 25);
        if (x > w / 3 && x < w / 2 && y > h / 3 && y < h / 2) { p[0] = 255; p[1] = 255; p[2] = 255; }
    }
    return im;
}

int main(int argc, char **argv)
{
    if (argc >= 2 && !strcmp(argv[1], "enc")) {   /* enc mode fs ppm foff snr picw pich out.f32 */
        const sstv_mode *m = sstv_mode_by_id(argv[2]);
        sstv_tx_opts o; sstv_tx_defaults(&o);
        o.fs = atof(argv[3]); o.clock_ppm = atof(argv[4]); o.freq_offset = atof(argv[5]); o.snr_db = atof(argv[6]);
        image *im = testpic(atoi(argv[7]), atoi(argv[8]));
        long n; float *x = sstv_encode(m, im, &o, &n);
        if (argc > 9) dump(argv[9], x, n * 4);
        printf("%ld %016llx\n", n, fnv(x, n * 4));
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "fit")) {   /* fit picw pich W H out.rgb */
        image *im = testpic(atoi(argv[2]), atoi(argv[3]));
        image *o = img_fit(im, atoi(argv[4]), atoi(argv[5]));
        printf("%016llx\n", fnv(o->px, (long)o->w * o->h * 3));
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "fsk")) {   /* fsk call fs lead out.f32 */
        long n; float *x = fskid_tx_ex(argv[2], atof(argv[3]), atof(argv[4]), &n);
        printf("%ld %016llx\n", n, fnv(x, n * 4));
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "dec")) {   /* dec in.f32 fs mode|- nr outprefix: as sstv_dec, raw RGB out + info */
        long nb; float *x = slurp(argv[2], &nb); long n = nb / 4; double fs = atof(argv[3]);
        const sstv_mode *forced = strcmp(argv[4], "-") ? sstv_mode_by_id(argv[4]) : NULL;
        int flags = atoi(argv[5]) ? SSTV_NR : 0;
        float *y; float *f = fm_demod_buffer_ex(x, n, fs, &y);
        sstv_fbuf fb; sstv_fbuf_init(&fb, f, n, fs);
        float *ny; float *nf = fm_demod_buffer_narrow(x, n, fs, &ny);
        sstv_fbuf nfb; sstv_fbuf_init(&nfb, nf, n, fs); nfb.fc = NFM_CENTER; nfb.y = ny; fb.nb = &nfb;
        long nrow = (long)(n * 1000.0 / fs) + 2;
        float *T = calloc((size_t)nrow * TS_NB, sizeof(float));
        tonespec *ts = ts_new(fs, 0); float row[TS_NB];
        for (long i = 0; i < n; i++) { long j = ts_process(ts, x[i], row); if (j < 0 || j >= nrow) continue; memcpy(T + (size_t)j * TS_NB, row, sizeof row); fb.tn = j + 1; }
        fb.y = y; fb.T = T; fb.t0f = 0; fb.tstep = fs / 1000.0;
        long from = 0; int count = 0;
        for (;;) {
            sstv_vis v; int have_vis = sstv_vis_find(&fb, from, &v);
            double t0 = 0, off = NAN, tss; const sstv_mode *m = NULL, *am = NULL;
            double hdr = have_vis && v.narrow ? 0.952 * fs : 0;
            const char *how;
            if (forced && sstv_sync_find(&fb, forced, from, 0, &tss) && (!have_vis || tss < v.img_start - hdr - fs)) { m = forced; t0 = tss; how = "sync"; }
            else if (!forced && sstv_auto_find(&fb, from, 0, &am, &tss) && (!have_vis || tss < v.img_start - hdr - fs)) { m = am; t0 = tss; how = "auto"; }
            else if (have_vis) {
                const sstv_mode *chk = NULL; how = "vis";
                if (forced) m = forced;
                else if (v.complete) { m = sstv_mode_by_vis(v.code); if (sstv_vis_resolve(&fb, &v, 1, &chk) == 1 && chk != m) { m = chk; v.complete = 0; v.code = -3; how = "vis-fixed"; } }
                else if (sstv_vis_resolve(&fb, &v, 1, &m) != 1) m = NULL;
                if (!m) { from = (long)v.img_start; continue; }
                t0 = v.img_start; off = v.offset;
            } else break;
            sstv_rxinfo info;
            image *img = sstv_decode_ex(&fb, m, t0, off, flags, &info);
            if (argc > 6) { char name[512]; snprintf(name, sizeof name, "%s_%d.rgb", argv[6], count + 1); dump(name, img->px, (long)img->w * img->h * 3); }
            count++;
            printf("%s %s %016llx %d %d %016llx %016llx %d %016llx %016llx %016llx %d %016llx %016llx %d ",
                   m->id, how, bits(t0), have_vis, have_vis ? v.code : 0, bits(have_vis ? v.offset : 0), bits(have_vis ? v.img_start : 0),
                   info.syncs, bits(info.line_ms), bits(info.clock_ppm), bits(info.end), info.last_sync, bits(info.offset), bits(info.snr), info.nlq);
            for (int i = 0; i < info.nlq; i++) printf("%02x", info.lq[i]);
            printf(" %016llx\n", fnv(img->px, (long)img->w * img->h * 3));
            image_free(img);
            from = (long)info.end;
            if (from >= n) break;
        }
        if (!count) printf("none\n");
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "fm")) {    /* fm in.f32 fs: both discriminators' streams and the tone rows, hashed */
        long nb; float *x = slurp(argv[2], &nb); long n = nb / 4; double fs = atof(argv[3]);
        float *y, *ny; float *f = fm_demod_buffer_ex(x, n, fs, &y); float *nf = fm_demod_buffer_narrow(x, n, fs, &ny);
        long nrow = (long)(n * 1000.0 / fs) + 2, tn = 0;
        float *T = calloc((size_t)nrow * TS_NB, sizeof(float));
        tonespec *ts = ts_new(fs, 0); float row[TS_NB];
        for (long i = 0; i < n; i++) { long j = ts_process(ts, x[i], row); if (j < 0 || j >= nrow) continue; memcpy(T + (size_t)j * TS_NB, row, sizeof row); tn = j + 1; }
        printf("%016llx %016llx %016llx %016llx %ld %016llx\n", fnv(f, n * 4), fnv(y, n * 8), fnv(nf, n * 4), fnv(ny, n * 8), tn, fnv(T, tn * TS_NB * 4));
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "fskrx")) { /* fskrx in.f32 fs: the FSK IDs heard on the wide discriminator, as the live receiver feeds it */
        long nb; float *x = slurp(argv[2], &nb); long n = nb / 4;
        fskid_rx r; fskid_init(&r, atof(argv[3]), heard, &r);
        fmdemod *d = fmdemod_new(atof(argv[3]));
        for (long i = 0; i < n; i++) fskid_process(&r, fmdemod_process(d, x[i]));
        if (!nheard) printf("none");
        printf("\n");
        return 0;
    }
    fprintf(stderr, "harness enc|fit|fsk|dec|fm|fskrx ...\n");
    return 1;
}
