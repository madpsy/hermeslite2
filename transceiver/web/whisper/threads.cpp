// The speech recogniser on several threads: what's ours in the threaded build (build.sh). The rest is the receiver project's
// recogniser as it stands (its clients/electron/whisper), which asks whisper.cpp for one thread, as a page without
// cross-origin isolation has no more; ours has it from our server (web.rs), so here the calls that matter are
// wrapped at link time (-Wl,--wrap) instead of its sources changed.
#include <emscripten.h>

#include "ggml-cpu.h"
#include "whisper.h"

namespace {
int g_threads = 1;
ggml_threadpool_t g_pool = nullptr;
bool g_model = false;
}  // namespace

extern "C" {

// How many threads the speech model has, this one among them. Before the first utterance.
EMSCRIPTEN_KEEPALIVE void stt_threads(int n) {
    if (n >= 1 && !g_pool) g_threads = n;
}

// The model's computing is what's shared out, in whisper_full alone (the voice activity's is too little to). Not by
// whisper's own count of threads: with more than one it also starts threads of its own, at each utterance's spectrogram
// and second tries, and lets them go after, which can't be done here: in a browser a thread is a worker, taken back only
// once the one that made it returns to its event loop, which in the middle of an utterance this one doesn't. There
// would be none left to have.
int __real_whisper_full(whisper_context *ctx, whisper_full_params params, const float *samples, int n_samples);
int __wrap_whisper_full(whisper_context *ctx, whisper_full_params params, const float *samples, int n_samples) {
    g_model = true;
    const int rc = __real_whisper_full(ctx, params, samples, n_samples);
    g_model = false;
    return rc;
}

struct ggml_cplan __real_ggml_graph_plan(const struct ggml_cgraph *graph, int n_threads, struct ggml_threadpool *pool);
struct ggml_cplan __wrap_ggml_graph_plan(const struct ggml_cgraph *graph, int n_threads, struct ggml_threadpool *pool) {
    return __real_ggml_graph_plan(graph, g_model ? g_threads : n_threads, pool);
}

// (ggml's, likewise: it makes threads for each graph and lets them go after, so one pool is made here, and kept)
enum ggml_status __real_ggml_graph_compute(struct ggml_cgraph *graph, struct ggml_cplan *plan);
enum ggml_status __wrap_ggml_graph_compute(struct ggml_cgraph *graph, struct ggml_cplan *plan) {
    if (plan->n_threads > 1 && !plan->threadpool) {
        if (!g_pool) {
            ggml_threadpool_params p = ggml_threadpool_params_default(g_threads);
            g_pool = ggml_threadpool_new(&p);
        }
        plan->threadpool = g_pool;
    }
    return __real_ggml_graph_compute(graph, plan);
}

}  // extern "C"
