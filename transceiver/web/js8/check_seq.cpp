// Every period of the submodes of SET straight through one Decoder (or a fresh one each), its events printed; for
// check.sh: Ultra, which the original's own schedule hasn't, and a used decoder against a new one.
//   check_seq SET [--fresh] WAV...
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iterator>
#include <memory>
#include <string>
#include <vector>
#include "js8_decoder.h"
#include "js8_oracle.h"
using namespace skimmer::js8;
int main(int argc, char** argv) {
    const int set = std::atoi(argv[1]);
    bool fresh = false;
    std::vector<std::string> files;
    for (int i = 2; i < argc; ++i) std::strcmp(argv[i], "--fresh") ? files.push_back(argv[i]) : (void)(fresh = true);
    auto d = std::make_unique<Decoder>();
    struct S { int bit, period, id; };
    const S all[] = {{0, 15, Normal}, {1, 10, Fast}, {2, 6, Turbo}, {3, 30, Slow}, {4, 4, Ultra}};
    for (const auto& name : files) {
        std::ifstream f(name, std::ios::binary);
        const std::vector<char> b((std::istreambuf_iterator<char>(f)), {});
        const auto* x = reinterpret_cast<const int16_t*>(b.data() + 44);
        const size_t n = (b.size() - 44) / 2;
        for (size_t min = 0; min * RX_SAMPLE_SIZE < n; ++min) {
            std::vector<int16_t> d2(RX_SAMPLE_SIZE);
            const size_t at = min * RX_SAMPLE_SIZE, m = std::min<size_t>(RX_SAMPLE_SIZE, n - at);
            std::memcpy(d2.data(), x + at, m * 2);
            for (const auto& s : all) {
                if (!(set & (1 << s.bit))) continue;
                for (int k = 0; k < 60 / s.period; ++k) {
                    DecParams p;
                    p.nutc = static_cast<int>(min) * 100 + k * s.period;
                    p.nfqso = 1500; p.nfa = 0; p.nfb = 5000; p.syncStats = true;
                    const int pos = k * s.period * RX_SAMPLE_RATE, sz = s.period * RX_SAMPLE_RATE;
                    (s.bit == 0 ? p.kposA : s.bit == 1 ? p.kposB : s.bit == 2 ? p.kposC : s.bit == 3 ? p.kposE : p.kposI) = pos;
                    (s.bit == 0 ? p.kszA : s.bit == 1 ? p.kszB : s.bit == 2 ? p.kszC : s.bit == 3 ? p.kszE : p.kszI) = sz;
                    p.nsubmodes = 1 << s.bit;
                    if (fresh) d = std::make_unique<Decoder>();
                    d->decode(d2.data(), p, [&](const event::Variant& e) {
                        if (auto* t = std::get_if<event::Decoded>(&e)) std::printf("D %d %d %d %a %a %s %d %a %d\n", static_cast<int>(min), k, t->snr, t->xdt, t->frequency, t->data.c_str(), t->type, t->quality, t->mode);
                        else std::printf("%s\n", oracle::event(e).c_str());
                    });
                }
            }
        }
    }
}
