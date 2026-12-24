// hl2fst4.cpp's decoders on WAV files (12 kHz, 16 bits, mono, a period each), to compare with WSJT-X's jt9
// (compare.py): a line a decode, the file's name before what hl2fst4.cpp says. Built natively or, for Node, with
// Emscripten (-sNODERAWFS): the same program.
//
//   decode f|w PERIOD DEPTH LO HI RX TOL PROGRESS "MINE THEIRS" FILE.wav...
//
// One decoder for all the files, in their order, as one jt9 has. License: GNU GPL v3.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

struct Handle;
extern "C" {
Handle* fst4_new();
void fst4_free(Handle*);
float* fst4_samples(Handle*, int);
char* fst4_text(Handle*, int);
const char* fst4_out(Handle*);
int fst4_decode(Handle*, int, int, int, int, int, int);
int fst4w_decode(Handle*, int, int, int, int);
}

int main(int argc, char** argv) {
    if (argc < 11) return 2;
    const bool wspr = argv[1][0] == 'w';
    int n[8];
    for (int i = 2; i < 9; ++i) n[i - 1] = std::atoi(argv[i]);  // PERIOD DEPTH LO HI RX TOL PROGRESS
    std::string calls = argv[9];
    const size_t gap = calls.find(' ');
    if (wspr) calls = calls.substr(0, gap);
    else if (gap != std::string::npos) calls[gap] = '\n';
    Handle* h = fst4_new();
    for (int a = 10; a < argc; ++a) {
        FILE* f = std::fopen(argv[a], "rb");
        if (!f) return 1;
        const size_t want = static_cast<size_t>(n[1]) * 12000;
        std::vector<int16_t> x(want);
        std::fseek(f, 44, SEEK_SET);
        size_t got = std::fread(x.data(), 2, want, f);
        std::fclose(f);
        got = got / 3456 * 3456;  // jt9 reads whole blocks of 3456 samples
        float* s = fst4_samples(h, static_cast<int>(want));
        for (size_t i = 0; i < got; ++i) s[i] = static_cast<float>(x[i]) / 32768.0f;
        if (!calls.empty()) std::memcpy(fst4_text(h, static_cast<int>(calls.size())), calls.data(), calls.size());
        else fst4_text(h, 0);
        if (wspr) fst4w_decode(h, n[1], n[2], n[5], n[6]);
        else fst4_decode(h, n[1], n[2], n[3], n[4], n[5], n[7]);
        const std::string out = fst4_out(h);
        for (size_t at = 0; at < out.size();) {
            const size_t end = out.find('\n', at);
            std::printf("%s|%s\n", argv[a], out.substr(at, end - at).c_str());
            at = end + 1;
        }
        std::fflush(stdout);
    }
    fst4_free(h);
}
