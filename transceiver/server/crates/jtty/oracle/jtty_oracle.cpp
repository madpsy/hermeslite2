// WSJT-X 3.3.0-beta13's JTTY encoder as the reference for crates/jtty: its own functions (lib/jtty/JttyTransmit.cpp,
// genjtty.f90, gen_jttywave.f90, linked from WSJT-X's own Release build), driven by lines on standard input, one
// answer line (or a few) for each on standard output. Fields are tab-separated; text is UTF-8 with \n, \r, \t,
// \0 and \\ escaped, both ways.
//
//   P <text>                                  prepareTransmitText: P <substituted 0/1> <text>
//   T <profile 0-2> <final 0/1> <text>        encodeTransmitText: T <status> <substituted> <segments>, then per
//                                             segment S <final> <source offset> <source length> <source text>
//                                             <transmit text> <frames, comma-separated 34-bit strings>
//                                             <tones, digits> <frame char starts, comma-separated>
//   W <tones digits> <f0> <rate> <every>      gen_jttywave (real, as renderTransmitTones calls it: nsps 384 at
//                                             12 kHz scaled, BT 2.0): W <samples> then <index>:<value> for the first
//                                             and last 64 samples and every <every>th; I <index>:<int16> the same
//                                             points of renderTransmitTones' 16-bit samples
//   M <template> <my> <his> <serial> <grid> <snr> <profile> <exchange>
//                                             expandLiteralMacro: M <text>
//   H <profile> <final> <open> <text>         jtty_tx_encode (typed text, JttyTransmitHost.cpp's planTransmitText
//                                             keeping each message within a receiver's 80 columns), the receiver's
//                                             message before it <open> as "columns,separator", or "c": the one the
//                                             last encoded H left: H <status> <segments> <substituted> <columns>
//                                             <separator>, then per segment G <final> <text, trimmed> <transmit
//                                             text> <frames, comma-separated>
//
// Built and run by run.sh in the WSJT-X oracle image on the build host.

#include <cstdio>
#include <iostream>
#include <sstream>
#include <string>
#include <vector>

#include "JttyTransmit.hpp"
#include "JttyTransmitHost.hpp"

using namespace Jtty::Encoder;

static std::vector<std::string> split_tabs(std::string const& line)
{
    std::vector<std::string> out;
    std::string cur;
    for (char c : line) {
        if (c == '\t') {
            out.push_back(cur);
            cur.clear();
        } else {
            cur += c;
        }
    }
    out.push_back(cur);
    return out;
}

static std::string unescape(std::string const& s)
{
    std::string out;
    for (std::size_t i = 0; i < s.size(); ++i) {
        if (s[i] == '\\' && i + 1 < s.size()) {
            char c = s[++i];
            out += c == 'n' ? '\n' : c == 'r' ? '\r' : c == 't' ? '\t' : c == '0' ? '\0' : c;
        } else {
            out += s[i];
        }
    }
    return out;
}

static std::string esc(std::u16string const& u)
{
    std::string out;
    for (char c : toUtf8(u)) {
        if (c == '\n') out += "\\n";
        else if (c == '\r') out += "\\r";
        else if (c == '\t') out += "\\t";
        else if (c == '\0') out += "\\0";
        else if (c == '\\') out += "\\\\";
        else out += c;
    }
    return out;
}

static std::string join_ints(std::vector<int> const& v)
{
    std::string s;
    for (std::size_t i = 0; i < v.size(); ++i) {
        if (i) s += ',';
        s += std::to_string(v[i]);
    }
    return s;
}

static std::vector<std::size_t> points(std::size_t n, std::size_t every)
{
    std::vector<std::size_t> p;
    for (std::size_t i = 0; i < n; ++i) {
        if (i < 64 || i + 64 >= n || (every && i % every == 0)) p.push_back(i);
    }
    return p;
}

int main()
{
    int open_columns = 0, open_separator = 0;
    std::string line;
    while (std::getline(std::cin, line)) {
        if (line.empty()) continue;
        auto f = split_tabs(line);
        if (f[0] == "P" && f.size() == 2) {
            auto p = prepareTransmitText(fromUtf8(unescape(f[1])));
            std::cout << "P\t" << (p.substituted ? 1 : 0) << '\t' << esc(p.text) << '\n';
        } else if (f[0] == "T" && f.size() == 4) {
            auto profile = static_cast<Jtty::NativeExchangeProfile>(std::stoi(f[1]));
            auto e = encodeTransmitText(fromUtf8(unescape(f[3])), profile, f[2] == "1");
            std::cout << "T\t" << static_cast<int>(e.status) << '\t' << (e.substituted ? 1 : 0) << '\t'
                      << e.segments.size() << '\n';
            for (auto const& s : e.segments) {
                std::string frames;
                for (std::size_t i = 0; i < s.frames.size(); ++i) {
                    if (i) frames += ',';
                    frames += s.frames[i];
                }
                std::string tones;
                for (int t : s.transmit.tones) tones += char('0' + t);
                std::cout << "S\t" << (s.final ? 1 : 0) << '\t' << s.source.offset << '\t' << s.source.length << '\t'
                          << esc(s.source.text) << '\t' << esc(s.transmit.text) << '\t' << frames << '\t'
                          << tones << '\t' << join_ints(s.transmit.frameCharStarts) << '\n';
            }
        } else if (f[0] == "W" && f.size() == 5) {
            std::vector<int> tones;
            for (char c : f[1]) tones.push_back(c - '0');
            float f0 = std::stof(f[2]);
            int rate = std::stoi(f[3]);
            std::size_t every = std::stoul(f[4]);
            int nsym = static_cast<int>(tones.size());
            int nsps = 384 * rate / 12000;
            float bt = 2.0f;
            float fsample = float(rate);
            int icmplx = 0;
            int nwave = nsps * nsym;
            std::vector<float> wave(nwave > 0 ? nwave : 1);
            gen_jttywave_(tones.data(), &nsym, &nsps, &bt, &fsample, &f0, wave.data(), wave.data(), &icmplx, &nwave);
            std::cout << "W\t" << nwave;
            char buf[64];
            for (auto i : points(std::size_t(nwave), every)) {
                std::snprintf(buf, sizeof buf, "\t%zu:%.9g", i, double(wave[i]));
                std::cout << buf;
            }
            std::cout << '\n';
            auto pcm = renderTransmitTones(tones.data(), nsym, rate, f0);
            std::cout << "I\t" << pcm.size();
            for (auto i : points(pcm.size(), every)) std::cout << '\t' << i << ':' << pcm[i];
            std::cout << '\n';
        } else if (f[0] == "M" && f.size() == 9) {
            auto profile = static_cast<Jtty::NativeExchangeProfile>(std::stoi(f[7]));
            auto ctx = nativeMacroContext(fromUtf8(unescape(f[2])), fromUtf8(unescape(f[3])), std::stoi(f[4]),
                                          fromUtf8(unescape(f[5])),
                                          std::stoi(f[6]), profile, fromUtf8(unescape(f[8])));
            std::cout << "M\t" << esc(expandLiteralMacro(fromUtf8(unescape(f[1])), ctx)) << '\n';
        } else if (f[0] == "H" && f.size() == 5) {
            int columns = open_columns, separator = open_separator;
            if (f[3] != "c") {
                auto comma = f[3].find(',');
                columns = std::stoi(f[3].substr(0, comma));
                separator = std::stoi(f[3].substr(comma + 1));
            }
            std::string text = unescape(f[4]);
            auto handle = jtty_tx_encode(0, text.data(), int(text.size()), "", 0, "", 0, "", -1, "", -1, 0, 0, 0, 0,
                                         std::stoi(f[1]), f[2] == "1" ? 1 : 0, columns, separator);
            int nseg = 0, substituted = 0;
            int status = jtty_tx_status(handle, &nseg, &substituted);
            int oc = 0, os = 0;
            jtty_tx_open(handle, &oc, &os);
            if (status == 0) {
                open_columns = oc;
                open_separator = os;
            }
            std::cout << "H\t" << status << '\t' << nseg << '\t' << substituted << '\t' << oc << '\t' << os << '\n';
            for (int i = 0; i < nseg; ++i) {
                std::vector<int> tones(16 * 59);
                std::vector<char> frames(16 * 34);
                std::vector<char> t(80), canon(80);
                int nframes = 0, tl = 0, cl = 0, fin = 0, sub = 0;
                jtty_tx_segment(handle, i, tones.data(), frames.data(), &nframes, t.data(), &tl, canon.data(), &cl, &fin,
                                &sub);
                std::string fs;
                for (int k = 0; k < nframes; ++k) {
                    if (k) fs += ',';
                    fs += std::string(frames.data() + k * 34, 34);
                }
                std::cout << "G\t" << fin << '\t' << esc(fromUtf8(std::string(t.data(), tl))) << '\t'
                          << esc(fromUtf8(std::string(canon.data(), cl))) << '\t' << fs << '\n';
            }
            jtty_tx_destroy(handle);
        } else {
            std::cerr << "jtty_oracle: bad line: " << line << '\n';
            return 2;
        }
    }
    return 0;
}
