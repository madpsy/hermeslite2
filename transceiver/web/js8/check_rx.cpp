// hl2js8_rx.cpp driven as the page's worker drives it, for check.sh: built native and as WebAssembly, the two must
// print the same. A 12 kHz mono WAV from the start of a UTC minute, 100 ms at a time, and a script of what happens to
// it (a line each, at the second given of the audio):
//   AT lose S       S seconds of audio never came           AT clock MS     the stamps step by MS from here on
//   AT dial HZ      the receiver is tuned to HZ             AT listen SET   other submodes
//   AT station CALL GRID [GROUP...]                         AT fresh        closed, and opened again
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iterator>
#include <map>
#include <sstream>
#include <string>
#include <vector>

class Rx;
extern "C" {
int hl2js8_prepare(int);
Rx* hl2js8_open();
void hl2js8_close(Rx*);
void hl2js8_listen(Rx*, int);
void hl2js8_station(Rx*, const char*, const char*, const char*);
int16_t* hl2js8_in(Rx*, int);
void hl2js8_push(Rx*, int, double, int);
const char* hl2js8_take(Rx*);
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    std::ifstream f(argv[1], std::ios::binary);
    const std::vector<char> b((std::istreambuf_iterator<char>(f)), {});
    if (b.size() < 44) return 2;
    const auto* pcm = reinterpret_cast<const int16_t*>(b.data() + 44);
    const size_t samples = (b.size() - 44) / 2;
    std::multimap<double, std::string> script;
    std::ifstream s(argv[2]);
    for (std::string l; std::getline(s, l);)
        if (!l.empty() && l[0] != '#') script.emplace(std::atof(l.c_str()), l.substr(l.find(' ') + 1));
    int set = 15, dial = 7078000;
    std::string station = "K1ABC FN42", empty = "{\"frames\":[],\"messages\":[],\"rows\":[],\"gone\":[],\"calls\":[],\"spots\":[],\"runs\":[]}";
    Rx* h = nullptr;
    const auto open = [&] {
        if (h) hl2js8_close(h);
        h = hl2js8_open();
        hl2js8_listen(h, set);
        std::istringstream w(station);
        std::string call, grid, groups;
        w >> call >> grid;
        std::getline(w, groups);
        hl2js8_station(h, call.c_str(), grid.c_str(), groups.c_str());
    };
    if (hl2js8_prepare(set)) return 1;
    open();
    double clock = 1'791'417'600'000.0;
    constexpr size_t N = 1200;
    for (size_t at = 0; at + N <= samples; at += N) {
        const double t = static_cast<double>(at) / 12000;
        for (auto it = script.begin(); it != script.end() && it->first <= t; it = script.erase(it)) {
            std::istringstream w(it->second);
            std::string what;
            double v = 0;
            w >> what;
            std::printf("%.1f %s\n", t, it->second.c_str());
            if (what == "station") {
                std::getline(w, station);
                open();
                continue;
            }
            w >> v;
            if (what == "lose") at += static_cast<size_t>(v * 10) * N;
            else if (what == "clock") clock += v;
            else if (what == "dial") dial = static_cast<int>(v);
            else if (what == "listen") hl2js8_prepare(set = static_cast<int>(v)), hl2js8_listen(h, set);
            else if (what == "fresh") open();
            else return 2;
        }
        if (at + N > samples) break;
        int16_t* to = hl2js8_in(h, N);
        std::copy_n(pcm + at, N, to);
        hl2js8_push(h, N, clock + static_cast<double>(at) / 12, dial);
        const std::string got = hl2js8_take(h);
        if (got != empty) std::printf("%.1f %s\n", t, got.c_str());
    }
    hl2js8_close(h);
    return 0;
}
