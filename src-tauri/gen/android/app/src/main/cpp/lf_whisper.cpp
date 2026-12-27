#include "whisper.h"

#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>

namespace {

std::mutex g_whisper_mutex;
whisper_context* g_ctx = nullptr;
std::string g_loaded_model;

char* alloc_cstr(const std::string& s) {
    char* out = static_cast<char*>(std::malloc(s.size() + 1));
    if (out) {
        std::memcpy(out, s.c_str(), s.size() + 1);
    }
    return out;
}

bool ensure_model_loaded_locked(const char* model_path) {
    std::string requested(model_path);
    if (!g_ctx || g_loaded_model != requested) {
        if (g_ctx) {
            whisper_free(g_ctx);
            g_ctx = nullptr;
            g_loaded_model.clear();
        }
        whisper_context_params cparams = whisper_context_default_params();
        cparams.use_gpu = false;
        g_ctx = whisper_init_from_file_with_params(model_path, cparams);
        if (!g_ctx) {
            return false;
        }
        g_loaded_model = requested;
    }
    return true;
}

} // namespace

extern "C" __attribute__((visibility("default"))) int lf_whisper_prewarm(
    const char* model_path
) {
    if (!model_path || model_path[0] == '\0') {
        return -1;
    }
    std::lock_guard<std::mutex> lock(g_whisper_mutex);
    return ensure_model_loaded_locked(model_path) ? 0 : -2;
}

extern "C" __attribute__((visibility("default"))) char* lf_whisper_transcribe(
    const char* model_path,
    const float* samples,
    int n_samples,
    const char* lang,
    const char* prompt
) {
    if (!model_path || !samples || n_samples <= 0) {
        return alloc_cstr("ERR:Invalid Whisper input buffer");
    }

    std::lock_guard<std::mutex> lock(g_whisper_mutex);
    if (!ensure_model_loaded_locked(model_path)) {
        return alloc_cstr("ERR:Failed to load Whisper GGML model file");
    }

    whisper_full_params params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    const unsigned hw = std::thread::hardware_concurrency();
    params.n_threads = static_cast<int>(std::min<unsigned>(4u, std::max<unsigned>(1u, hw)));
    params.greedy.best_of = 1;
    params.no_context = true;
    params.suppress_blank = true;
    params.print_progress = false;
    params.print_realtime = false;
    params.print_special = false;
    params.print_timestamps = false;
    params.no_timestamps = true;
    params.single_segment = false;

    if (lang && lang[0] != '\0') {
        params.language = lang;
        params.detect_language = false;
    } else {
        params.language = nullptr;
        params.detect_language = true;
    }
    if (prompt && prompt[0] != '\0') {
        params.initial_prompt = prompt;
    }

    if (whisper_full(g_ctx, params, samples, n_samples) != 0) {
        return alloc_cstr("ERR:Whisper inference failed");
    }

    const int n_seg = whisper_full_n_segments(g_ctx);
    std::string out;
    for (int i = 0; i < n_seg; ++i) {
        const char* seg = whisper_full_get_segment_text(g_ctx, i);
        if (seg) {
            out += seg;
        }
    }
    return alloc_cstr(out);
}

extern "C" __attribute__((visibility("default"))) void lf_whisper_free(char* ptr) {
    std::free(ptr);
}
