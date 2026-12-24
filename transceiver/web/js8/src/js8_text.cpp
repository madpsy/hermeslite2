// JS8Call's receive-side text layer (js8_text.h): varicode.cpp, jsc.cpp,
// decodedtext.cpp and Radio::base_callsign, function by function in the
// reference's order and with its names, Qt replaced by js8_qstr.h.
//
// Contains JS8Call code (GPLv3; varicode.cpp and jsc.cpp
// (C) 2018 Jordan Sherer <kn4crd@gmail.com>).
#include "js8_text.h"

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <set>

namespace skimmer::js8 {

namespace jsc {
// js8_jsc_data.cpp
extern const char WORDS[];
extern const std::uint32_t WORD_OFFSETS[262144];
}  // namespace jsc

namespace varicode {

namespace {

using qstr::mid;

const int nalphabet = 41;
const std::string kAlphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";
const std::string kAlphabet72 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-+/?.";
const std::string kAlphanumeric = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ /@";

const std::map<std::string, int> kDirectedCmds = {
    {" HEARTBEAT", -1}, {" HB", -1},         {" CQ", -1},          {" SNR?", 0},         {"?", 0},
    {" DIT DIT", 1},    {" HEARING?", 3},    {" GRID?", 4},        {">", 5},             {" STATUS?", 6},
    {" STATUS", 7},     {" HEARING", 8},     {" MSG", 9},          {" MSG TO:", 10},     {" QUERY", 11},
    {" QUERY MSGS", 12}, {" QUERY MSGS?", 12}, {" QUERY CALL", 13}, {" GRID", 15},       {" INFO?", 16},
    {" INFO", 17},      {" FB", 18},         {" HW CPY?", 19},     {" SK", 20},          {" RR", 21},
    {" QSL?", 22},      {" QSL", 23},        {" CMD", 24},         {" SNR", 25},         {" NO", 26},
    {" YES", 27},       {" 73", 28},         {" NACK", 2},         {" ACK", 14},         {" HEARTBEAT SNR", 29},
    {" AGN?", 30},      {"  ", 31},          {" ", 31},
};

const std::set<int> kAllowedCmds = {-1, 0,  1,  2,  3,  4,  5,  6,  7,  8,  9,  10, 11, 12, 13, 14, 15,
                                    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31};
const std::set<int> kAutoreplyCmds = {0, 2, 3, 4, 6, 9, 10, 11, 12, 13, 14, 16, 30};
const std::set<int> kBufferedCmds = {5, 9, 10, 11, 12, 13, 15, 24};
const std::set<int> kSnrCmds = {25, 29};
const std::map<int, int> kChecksumCmds = {{5, 16}, {9, 16}, {10, 16}, {11, 16}, {12, 16}, {13, 16}, {15, 0}, {24, 16}};

const std::map<std::string, std::string> kHuffTable = {
    {" ", "01"},        {"E", "100"},       {"T", "1101"},      {"A", "0011"},      {"O", "11111"},
    {"I", "11100"},     {"N", "10111"},     {"S", "10100"},     {"H", "00011"},     {"R", "00000"},
    {"D", "111011"},    {"L", "110011"},    {"C", "110001"},    {"U", "101101"},    {"M", "101011"},
    {"W", "001011"},    {"F", "001001"},    {"G", "000101"},    {"Y", "000011"},    {"P", "1111011"},
    {"B", "1111001"},   {".", "1110100"},   {"V", "1100101"},   {"K", "1100100"},   {"-", "1100001"},
    {"+", "1100000"},   {"?", "1011001"},   {"!", "1011000"},   {"\"", "1010101"},  {"X", "1010100"},
    {"0", "0010101"},   {"J", "0010100"},   {"1", "0010001"},   {"Q", "0010000"},   {"2", "0001001"},
    {"Z", "0001000"},   {"3", "0000101"},   {"5", "0000100"},   {"4", "11110101"},  {"9", "11110100"},
    {"8", "11110001"},  {"6", "11110000"},  {"7", "11101011"},  {"/", "11101010"},
};

const std::string kEOT = "\x04";

std::map<std::string, uint32_t> make_basecalls() {
    const char* names[] = {"<....>",    "@ALLCALL",  "@JS8NET",   "@DX/NA",    "@DX/SA",   "@DX/EU",    "@DX/AS",
                           "@DX/AF",    "@DX/OC",    "@DX/AN",    "@REGION/1", "@REGION/2", "@REGION/3", "@GROUP/0",
                           "@GROUP/1",  "@GROUP/2",  "@GROUP/3",  "@GROUP/4",  "@GROUP/5", "@GROUP/6",  "@GROUP/7",
                           "@GROUP/8",  "@GROUP/9",  "@COMMAND",  "@CONTROL",  "@NET",     "@NTS",      "@RESERVE/0",
                           "@RESERVE/1", "@RESERVE/2", "@RESERVE/3", "@RESERVE/4", "@APRSIS", "@RAGCHEW", "@JS8",
                           "@EMCOMM",   "@ARES",     "@MARS",     "@AMRRON",   "@RACES",   "@RAYNET",   "@RADAR",
                           "@SKYWARN",  "@CQ",       "@HB",       "@QSO",      "@QSOPARTY", "@CONTEST", "@FIELDDAY",
                           "@SOTA",     "@IOTA",     "@POTA",     "@QRP",      "@QRO"};
    std::map<std::string, uint32_t> m;
    uint32_t n = 1;
    for (const char* name : names) m[name] = nbasecall + n++;
    return m;
}
const std::map<std::string, uint32_t> kBasecalls = make_basecalls();

const std::map<uint32_t, std::string> kCqs = {{0, "CQ CQ CQ"}, {1, "CQ DX"}, {2, "CQ QRP"}, {3, "CQ CONTEST"},
                                              {4, "CQ FIELD"}, {5, "CQ FD"}, {6, "CQ CQ"},  {7, "CQ"}};
const std::map<uint32_t, std::string> kHbs = {{0, "HB"}, {1, "HB"}, {2, "HB"}, {3, "HB"},
                                              {4, "HB"}, {5, "HB"}, {6, "HB"}, {7, "HB"}};

// QString::indexOf(QChar): -1 when absent. at(i) == size reads the
// terminating NUL in Qt (never in the alphabets).
long long index_of(const std::string& alphabet, const std::string& s, size_t i) {
    if (i >= s.size()) return -1;
    size_t p = alphabet.find(s[i]);
    return p == std::string::npos ? -1 : static_cast<long long>(p);
}

int directed(const std::string& cmd) { return kDirectedCmds.at(cmd); }
bool known(const std::string& cmd) { return kDirectedCmds.count(cmd) != 0; }

// ---- The regular expressions (Appendix B), as backtracking matchers ----
//
// Elements of a pattern without groups that capture anything needed: a
// character class with {min,max} (greedy), \b (ASCII word characters, as
// PCRE2 without UCP), or an optional literal ("([/][P])?").
struct Elem {
    enum Kind { Cls, Boundary, OptLit } kind;
    bool (*in)(unsigned char);
    int min, max;
    const char* lit;
};

bool is_word(unsigned char c) {
    return (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_';
}
bool at_boundary(const std::string& s, size_t p) {
    bool a = p > 0 && is_word(static_cast<unsigned char>(s[p - 1]));
    bool b = p < s.size() && is_word(static_cast<unsigned char>(s[p]));
    return a != b;
}
bool c_digit(unsigned char c) { return c >= '0' && c <= '9'; }
bool c_upper(unsigned char c) { return c >= 'A' && c <= 'Z'; }
bool c_upper_digit(unsigned char c) { return c_digit(c) || c_upper(c); }
bool c_call(unsigned char c) { return c_upper_digit(c) || c == '/'; }
bool c_call_at(unsigned char c) { return c_call(c) || c == '@'; }
bool c_at(unsigned char c) { return c == '@'; }
bool c_slash(unsigned char c) { return c == '/'; }

bool match_seq(const Elem* e, size_t n, const std::string& s, size_t p, size_t& end) {
    if (n == 0) {
        end = p;
        return true;
    }
    switch (e->kind) {
    case Elem::Boundary:
        return at_boundary(s, p) && match_seq(e + 1, n - 1, s, p, end);
    case Elem::OptLit: {
        size_t l = std::strlen(e->lit);
        if (s.compare(p, l, e->lit) == 0 && p + l <= s.size() && match_seq(e + 1, n - 1, s, p + l, end)) return true;
        return match_seq(e + 1, n - 1, s, p, end);
    }
    case Elem::Cls: {
        int k = 0;
        while (k < e->max && p + k < s.size() && e->in(static_cast<unsigned char>(s[p + k]))) ++k;
        for (; k >= e->min; --k)
            if (match_seq(e + 1, n - 1, s, p + k, end)) return true;
        return false;
    }
    }
    return false;
}

// base_callsign_pattern:
// (?<callsign>\b(?<base>([0-9A-Z])?([0-9A-Z])([0-9])([A-Z])?([A-Z])?([A-Z])?)(?<portable>[/][P])?\b)
const Elem kBaseCall[] = {
    {Elem::Boundary, nullptr, 0, 0, nullptr},   {Elem::Cls, c_upper_digit, 0, 1, nullptr},
    {Elem::Cls, c_upper_digit, 1, 1, nullptr},  {Elem::Cls, c_digit, 1, 1, nullptr},
    {Elem::Cls, c_upper, 0, 1, nullptr},        {Elem::Cls, c_upper, 0, 1, nullptr},
    {Elem::Cls, c_upper, 0, 1, nullptr},        {Elem::OptLit, nullptr, 0, 0, "/P"},
    {Elem::Boundary, nullptr, 0, 0, nullptr},
};

// compound_callsign_pattern:
// (?<callsign>(?:[@]?|\b)(?<extended>[A-Z0-9\/@][A-Z0-9\/]{0,2}[\/]?[A-Z0-9\/]{0,3}[\/]?[A-Z0-9\/]{0,3})\b)
// as its two alternatives, tried in order.
const Elem kCompoundAlt1[] = {
    {Elem::Cls, c_at, 0, 1, nullptr},     {Elem::Cls, c_call_at, 1, 1, nullptr}, {Elem::Cls, c_call, 0, 2, nullptr},
    {Elem::Cls, c_slash, 0, 1, nullptr},  {Elem::Cls, c_call, 0, 3, nullptr},    {Elem::Cls, c_slash, 0, 1, nullptr},
    {Elem::Cls, c_call, 0, 3, nullptr},   {Elem::Boundary, nullptr, 0, 0, nullptr},
};
const Elem kCompoundAlt2[] = {
    {Elem::Boundary, nullptr, 0, 0, nullptr}, {Elem::Cls, c_call_at, 1, 1, nullptr}, {Elem::Cls, c_call, 0, 2, nullptr},
    {Elem::Cls, c_slash, 0, 1, nullptr},      {Elem::Cls, c_call, 0, 3, nullptr},    {Elem::Cls, c_slash, 0, 1, nullptr},
    {Elem::Cls, c_call, 0, 3, nullptr},       {Elem::Boundary, nullptr, 0, 0, nullptr},
};

bool match_base_at(const std::string& s, size_t p, size_t& end) {
    return match_seq(kBaseCall, sizeof kBaseCall / sizeof kBaseCall[0], s, p, end);
}
bool match_compound_at(const std::string& s, size_t p, size_t& end) {
    return match_seq(kCompoundAlt1, sizeof kCompoundAlt1 / sizeof kCompoundAlt1[0], s, p, end) ||
           match_seq(kCompoundAlt2, sizeof kCompoundAlt2 / sizeof kCompoundAlt2[0], s, p, end);
}

// grid_pattern (?<grid>[A-X]{2}[0-9]{2}(?:[A-X]{2}(?:[0-9]{2})?)*)+ at p.
// Nothing follows the group, so the greedy first path is the match; the
// outer + can never repeat (the inner * would already have taken the two
// letters it needs), so "grid", its last iteration, is the whole match.
bool c_ax(unsigned char c) { return c >= 'A' && c <= 'X'; }
bool match_grid_at(const std::string& s, size_t p, size_t& end) {
    auto ax = [&](size_t i) { return i < s.size() && c_ax(static_cast<unsigned char>(s[i])); };
    auto dg = [&](size_t i) { return i < s.size() && c_digit(static_cast<unsigned char>(s[i])); };
    if (!(ax(p) && ax(p + 1) && dg(p + 2) && dg(p + 3))) return false;
    size_t q = p + 4;
    while (ax(q) && ax(q + 1)) {
        q += 2;
        if (dg(q) && dg(q + 1)) q += 2;
    }
    end = q;
    return true;
}

// QRegularExpression::match / globalMatch: leftmost match from `from`.
template <class F>
bool search(F at, const std::string& s, size_t from, size_t& start, size_t& end) {
    for (size_t p = from; p <= s.size(); ++p) {
        if (at(s, p, end)) {
            start = p;
            return true;
        }
    }
    return false;
}

// QRegularExpression("[0-9][A-Z]|[A-Z][0-9]").match(s).hasMatch()
bool has_digit_letter_pair(const std::string& s) {
    for (size_t i = 0; i + 1 < s.size(); ++i) {
        unsigned char a = static_cast<unsigned char>(s[i]), b = static_cast<unsigned char>(s[i + 1]);
        if ((c_digit(a) && c_upper(b)) || (c_upper(a) && c_digit(b))) return true;
    }
    return false;
}

// varicode.cpp isValidCompoundCallsign (file static).
bool isValidCompoundCallsign(const std::string& callsign) {
    if (static_cast<long long>(callsign.size()) - qstr::count(callsign, '/') > 9) return false;
    size_t index = callsign.find('/');
    if (index != std::string::npos) return !kBasecalls.count(callsign.substr(0, index));
    if (qstr::starts_with(callsign, "@")) return true;
    if (callsign.size() > 2 && has_digit_letter_pair(callsign)) return true;
    return false;
}

}  // namespace

const char* const alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";
const char* const alphabet72 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-+/?.";
const char* const alphanumeric = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ /@";

const std::map<std::string, int>& directedCmds() { return kDirectedCmds; }
const std::map<std::string, uint32_t>& basecalls() { return kBasecalls; }
const std::map<std::string, std::string>& huffTable() { return kHuffTable; }

std::string directedCmdKey(int value) {
    for (const auto& [k, v] : kDirectedCmds)
        if (v == value) return k;
    return {};
}

std::string frameTypeString(uint8_t type) {
    static const char* const names[] = {"FrameHeartbeat", "FrameCompound", "FrameCompoundDirected", "FrameDirected",
                                        "FrameData",      "FrameUnknown",  "FrameDataCompressed"};
    if (type > FrameTypeMax) return "FrameUnknown";
    return names[type];
}

std::string rstrip(const std::string& str) {
    long long n = static_cast<long long>(str.size()) - 1;
    for (; n >= 0; --n) {
        if (qstr::is_space(static_cast<unsigned char>(str[static_cast<size_t>(n)]))) continue;
        return qstr::left(str, n + 1);
    }
    return "";
}

std::string lstrip(const std::string& str) {
    for (size_t n = 0; n < str.size(); ++n) {
        if (qstr::is_space(static_cast<unsigned char>(str[n]))) continue;
        return str.substr(n);
    }
    return "";
}

std::string cqString(int number) {
    auto it = kCqs.find(static_cast<uint32_t>(number));
    return it == kCqs.end() ? std::string() : it->second;
}

std::string hbString(int number) {
    auto it = kHbs.find(static_cast<uint32_t>(number));
    return it == kHbs.end() ? std::string() : it->second;
}

bool startsWithCQ(const std::string& text) {
    for (const auto& [k, cq] : kCqs)
        if (qstr::starts_with(text, cq)) return true;
    return false;
}

bool startsWithHB(const std::string& text) {
    for (const auto& [k, hb] : kHbs)
        if (qstr::starts_with(text, hb)) return true;
    return false;
}

// QString("%1%2").arg(snr >= 0 ? "+" : "").arg(snr, snr < 0 ? 3 : 2, 10, '0')
std::string formatSNR(int snr) {
    if (snr < -60 || snr > 60) return {};
    return qstr::arg(qstr::arg("%1%2", snr >= 0 ? "+" : ""), snr, snr < 0 ? 3 : 2, '0');
}

uint16_t crc16Kermit(const std::string& bytes) {
    uint16_t crc = 0;
    for (unsigned char b : bytes) {
        crc ^= b;
        for (int i = 0; i < 8; ++i) crc = (crc & 1) ? static_cast<uint16_t>((crc >> 1) ^ 0x8408) : static_cast<uint16_t>(crc >> 1);
    }
    return crc;
}

uint32_t crc32Bzip2(const std::string& bytes) {
    uint32_t crc = 0xFFFFFFFFu;
    for (unsigned char b : bytes) {
        crc ^= static_cast<uint32_t>(b) << 24;
        for (int i = 0; i < 8; ++i) crc = (crc & 0x80000000u) ? (crc << 1) ^ 0x04C11DB7u : crc << 1;
    }
    return crc ^ 0xFFFFFFFFu;
}

std::string checksum16(const std::string& input) {
    std::string checksum = pack16bits(crc16Kermit(qstr::to_utf8(input)));
    if (checksum.size() < 3) checksum += std::string(3 - checksum.size(), ' ');
    return checksum;
}

bool checksum16Valid(const std::string& checksum, const std::string& input) {
    return pack16bits(crc16Kermit(qstr::to_utf8(input))) == checksum;
}

std::string checksum32(const std::string& input) {
    std::string checksum = pack32bits(crc32Bzip2(qstr::to_utf8(input)));
    if (checksum.size() < 6) checksum += std::string(6 - checksum.size(), ' ');
    return checksum;
}

bool checksum32Valid(const std::string& checksum, const std::string& input) {
    return pack32bits(crc32Bzip2(qstr::to_utf8(input))) == checksum;
}

StringList parseCallsigns(const std::string& input) {
    StringList callsigns;
    size_t from = 0, start, end;
    while (search(match_compound_at, input, from, start, end)) {
        from = end;  // never an empty match
        std::string callsign = qstr::trimmed(input.substr(start, end - start));
        if (!isValidCallsign(callsign, nullptr)) continue;
        size_t s2, e2;
        if (search(match_grid_at, callsign, 0, s2, e2)) continue;
        callsigns.push_back(callsign);
    }
    return callsigns;
}

StringList parseGrids(const std::string& input) {
    StringList grids;
    size_t from = 0, start, end;
    while (search(match_grid_at, input, from, start, end)) {
        from = end;
        std::string grid = input.substr(start, end - start);
        if (grid == "RR73") continue;
        grids.push_back(grid);
    }
    return grids;
}

// No break after a match: the remaining keys are tried against the
// shortened bits in the same pass (the reference's quirk).
std::string huffDecode(const std::map<std::string, std::string>& huff, const Bits& bitvec) {
    std::string text;
    std::string bits = bitsToStr(bitvec);
    while (!bits.empty()) {
        bool found = false;
        for (const auto& [key, code] : huff) {
            if (qstr::starts_with(bits, code)) {
                if (key == kEOT) {
                    text += " ";
                    found = false;
                    break;
                }
                text += key;
                bits = mid(bits, static_cast<long long>(code.size()));
                found = true;
            }
        }
        if (!found) break;
    }
    return text;
}

Bits strToBits(const std::string& bitvec) {
    Bits bits;
    for (char ch : bitvec) bits.push_back(ch == '1');
    return bits;
}

std::string bitsToStr(const Bits& bitvec) {
    std::string bits;
    for (bool bit : bitvec) bits += bit ? '1' : '0';
    return bits;
}

Bits intToBits(uint64_t value, int expected) {
    Bits bits;
    while (value) {
        bits.insert(bits.begin(), static_cast<bool>(value & 1));
        value >>= 1;
    }
    if (expected)
        while (static_cast<int>(bits.size()) < expected) bits.insert(bits.begin(), false);
    return bits;
}

uint64_t bitsToInt(const Bits& value) {
    uint64_t v = 0;
    for (bool bit : value) v = (v << 1) + static_cast<int>(bit);
    return v;
}

uint8_t unpack5bits(const std::string& value) { return static_cast<uint8_t>(index_of(kAlphabet, value, 0)); }
std::string pack5bits(uint8_t packed) { return std::string(1, kAlphabet[packed % 32]); }
uint8_t unpack6bits(const std::string& value) { return static_cast<uint8_t>(index_of(kAlphabet, value, 0)); }
std::string pack6bits(uint8_t packed) { return std::string(1, kAlphabet[packed % 41]); }

uint16_t unpack16bits(const std::string& value) {
    int a = static_cast<int>(index_of(kAlphabet, value, 0));
    int b = static_cast<int>(index_of(kAlphabet, value, 1));
    int c = static_cast<int>(index_of(kAlphabet, value, 2));
    int unpacked = (nalphabet * nalphabet) * a + nalphabet * b + c;
    if (unpacked > (1 << 16) - 1) return 0;
    return static_cast<uint16_t>(unpacked & ((1 << 16) - 1));
}

std::string pack16bits(uint16_t packed) {
    std::string out;
    uint16_t tmp = static_cast<uint16_t>(packed / (nalphabet * nalphabet));
    out += kAlphabet[tmp];
    tmp = static_cast<uint16_t>((packed - (tmp * (nalphabet * nalphabet))) / nalphabet);
    out += kAlphabet[tmp];
    tmp = static_cast<uint16_t>(packed % nalphabet);
    out += kAlphabet[tmp];
    return out;
}

uint32_t unpack32bits(const std::string& value) {
    return static_cast<uint32_t>(unpack16bits(qstr::left(value, 3))) << 16 | unpack16bits(qstr::right(value, 3));
}

std::string pack32bits(uint32_t packed) {
    uint16_t a = static_cast<uint16_t>((packed & 0xFFFF0000u) >> 16);
    uint16_t b = static_cast<uint16_t>(packed & 0xFFFF);
    return pack16bits(a) + pack16bits(b);
}

uint64_t unpack64bits(const std::string& value) {
    return static_cast<uint64_t>(unpack32bits(qstr::left(value, 6))) << 32 | unpack32bits(qstr::right(value, 6));
}

std::string pack64bits(uint64_t packed) {
    uint32_t a = static_cast<uint32_t>((packed & 0xFFFFFFFF00000000ull) >> 32);
    uint32_t b = static_cast<uint32_t>(packed & 0xFFFFFFFF);
    return pack32bits(a) + pack32bits(b);
}

// The first 64 bits; the last 8 in *pRem. A character outside the alphabet
// is indexOf's -1, cast as the reference casts it (all ones).
uint64_t unpack72bits(const std::string& text, uint8_t* pRem) {
    uint64_t value = 0;
    const uint8_t mask2 = (1 << 2) - 1;
    for (int i = 0; i < 10; ++i)
        value |= static_cast<uint64_t>(index_of(kAlphabet72, text, static_cast<size_t>(i))) << (58 - 6 * i);
    uint8_t remHigh = static_cast<uint8_t>(index_of(kAlphabet72, text, 10));
    value |= remHigh >> 2;
    uint8_t remLow = static_cast<uint8_t>(index_of(kAlphabet72, text, 11));
    uint8_t rem = static_cast<uint8_t>(((remHigh & mask2) << 6) | remLow);
    if (pRem) *pRem = rem;
    return value;
}

std::string pack72bits(uint64_t value, uint8_t rem) {
    char packed[12];
    const uint8_t mask4 = (1 << 4) - 1;
    const uint8_t mask6 = (1 << 6) - 1;
    uint8_t remHigh = static_cast<uint8_t>(((value & mask4) << 2) | (rem >> 6));
    uint8_t remLow = rem & mask6;
    value >>= 4;
    packed[11] = kAlphabet72[remLow];
    packed[10] = kAlphabet72[remHigh];
    for (int i = 0; i < 10; ++i) {
        packed[9 - i] = kAlphabet72[value & mask6];
        value >>= 6;
    }
    return std::string(packed, 12);
}

std::string unpackAlphaNumeric22(uint32_t packed, bool* isFlag) {
    char word[4];
    if (isFlag) *isFlag = packed & 1;
    packed >>= 1;
    for (int i = 3; i >= 0; --i) {
        word[i] = kAlphanumeric[packed % 38];
        packed /= 38;
    }
    return std::string(word, 4);
}

// [39][38][38][2][38][38][38][2][38][38][38], spaces removed.
std::string unpackAlphaNumeric50(uint64_t packed) {
    char word[11];
    uint64_t tmp = packed % 38;
    word[10] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 38;
    word[9] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 38;
    word[8] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 2;
    word[7] = tmp ? '/' : ' ';
    packed /= 2;
    tmp = packed % 38;
    word[6] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 38;
    word[5] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 38;
    word[4] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 2;
    word[3] = tmp ? '/' : ' ';
    packed /= 2;
    tmp = packed % 38;
    word[2] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 38;
    word[1] = kAlphanumeric[tmp];
    packed /= 38;
    tmp = packed % 39;
    word[0] = kAlphanumeric[tmp];
    std::string value(word, 11);
    value.erase(std::remove(value.begin(), value.end(), ' '), value.end());
    return value;
}

// The first character's index is value / 7085880 <= 37 for 28 bits: always
// inside the 39-character alphabet.
std::string unpackCallsign(uint32_t value, bool portable) {
    for (const auto& [key, v] : kBasecalls)
        if (v == value) return key;
    char word[6];
    uint32_t tmp = value % 27 + 10;
    word[5] = kAlphanumeric[tmp];
    value /= 27;
    tmp = value % 27 + 10;
    word[4] = kAlphanumeric[tmp];
    value /= 27;
    tmp = value % 27 + 10;
    word[3] = kAlphanumeric[tmp];
    value /= 27;
    tmp = value % 10;
    word[2] = kAlphanumeric[tmp];
    value /= 10;
    tmp = value % 36;
    word[1] = kAlphanumeric[tmp];
    value /= 36;
    word[0] = kAlphanumeric[value];
    std::string callsign(word, 6);
    if (qstr::starts_with(callsign, "3D0")) callsign = "3DA0" + mid(callsign, 3);
    if (qstr::starts_with(callsign, "Q") && 'A' <= callsign[1] && callsign[1] <= 'Z') callsign = "3X" + mid(callsign, 1);
    if (portable) callsign = qstr::trimmed(callsign) + "/P";
    return qstr::trimmed(callsign);
}

std::string deg2grid(float dlong, float dlat) {
    char grid[6];
    if (dlong < -180) dlong += 360;
    if (dlong > 180) dlong -= 360;
    int nlong = static_cast<int>(60.0 * (180.0 - dlong) / 5);
    int n1 = nlong / 240;
    int n2 = (nlong - 240 * n1) / 24;
    int n3 = (nlong - 240 * n1 - 24 * n2);
    grid[0] = static_cast<char>('A' + n1);
    grid[2] = static_cast<char>('0' + n2);
    grid[4] = static_cast<char>('a' + n3);
    int nlat = static_cast<int>(60.0 * (dlat + 90) / 2.5);
    n1 = nlat / 240;
    n2 = (nlat - 240 * n1) / 24;
    n3 = (nlat - 240 * n1 - 24 * n2);
    grid[1] = static_cast<char>('A' + n1);
    grid[3] = static_cast<char>('0' + n2);
    grid[5] = static_cast<char>('a' + n3);
    return std::string(grid, 6);
}

std::string unpackGrid(uint16_t value) {
    if (value > nbasegrid) return "";
    float dlat = static_cast<float>(value % 180 - 90);
    float dlong = static_cast<float>(value / 180 * 2 - 180 + 2);
    return qstr::left(deg2grid(dlong, dlat), 4);
}

uint8_t unpackCmd(uint8_t value, uint8_t* pNum) {
    if (value & (1 << 7)) {
        if (pNum) *pNum = value & ((1 << 6) - 1);
        int cmd = directed(" SNR");
        if (value & (1 << 6)) cmd = directed(" HEARTBEAT SNR");
        return static_cast<uint8_t>(cmd);
    }
    if (pNum) *pNum = 0;
    return value & ((1 << 7) - 1);
}

bool isSNRCommand(const std::string& cmd) { return known(cmd) && kSnrCmds.count(directed(cmd)); }
bool isCommandAllowed(const std::string& cmd) { return known(cmd) && kAllowedCmds.count(directed(cmd)); }
// Every known command with a space counts, whatever buffered_cmds says.
bool isCommandBuffered(const std::string& cmd) {
    return known(cmd) && (qstr::contains(cmd, ' ') || kBufferedCmds.count(directed(cmd)));
}
int isCommandChecksumed(const std::string& cmd) {
    if (!known(cmd) || !kChecksumCmds.count(directed(cmd))) return 0;
    return kChecksumCmds.at(directed(cmd));
}
bool isCommandAutoreply(const std::string& cmd) { return known(cmd) && kAutoreplyCmds.count(directed(cmd)); }

bool isValidCallsign(const std::string& callsign, bool* pIsCompound) {
    if (kBasecalls.count(callsign)) {
        if (pIsCompound) *pIsCompound = false;
        return true;
    }
    // The first (leftmost) match spans the whole string only if it starts at 0.
    size_t end;
    if (match_base_at(callsign, 0, end) && end == callsign.size()) {
        if (pIsCompound) *pIsCompound = false;
        return callsign.size() > 2 && has_digit_letter_pair(callsign);
    }
    if (match_compound_at(callsign, 0, end) && end == callsign.size()) {
        bool isValid = isValidCompoundCallsign(callsign);
        if (pIsCompound) *pIsCompound = isValid;
        return isValid;
    }
    if (pIsCompound) *pIsCompound = false;
    return false;
}

bool isCompoundCallsign(const std::string& callsign) {
    if (kBasecalls.count(callsign) && !qstr::starts_with(callsign, "@")) return false;
    size_t end;
    if (match_base_at(callsign, 0, end) && end == callsign.size()) return false;
    if (!match_compound_at(callsign, 0, end) || end != callsign.size()) return false;
    return isValidCompoundCallsign(callsign);
}

bool isGroupAllowed(const std::string& group) { return group != "@APRSIS" && group != "@JS8NET"; }

StringList unpackHeartbeatMessage(const std::string& text, uint8_t* pType, bool* isAlt, uint8_t* pBits3) {
    uint8_t type = FrameHeartbeat;
    uint16_t num = nmaxgrid;
    uint8_t bits3 = 0;
    StringList unpacked = unpackCompoundFrame(text, &type, &num, &bits3);
    if (unpacked.empty() || type != FrameHeartbeat) return {};
    unpacked.push_back(unpackGrid(num & ((1 << 15) - 1)));
    if (isAlt) *isAlt = (num & (1 << 15));
    if (pType) *pType = type;
    if (pBits3) *pBits3 = bits3;
    return unpacked;
}

StringList unpackCompoundMessage(const std::string& text, uint8_t* pType, uint8_t* pBits3) {
    uint8_t type = FrameCompound;
    uint16_t extra = nmaxgrid;
    uint8_t bits3 = 0;
    StringList unpacked = unpackCompoundFrame(text, &type, &extra, &bits3);
    if (unpacked.empty() || (type != FrameCompound && type != FrameCompoundDirected)) return {};
    if (extra <= nbasegrid) {
        unpacked.push_back(" " + unpackGrid(extra));
    } else if (nusergrid <= extra && extra < nmaxgrid) {
        uint8_t num = 0;
        uint8_t cmd = unpackCmd(static_cast<uint8_t>(extra - nusergrid), &num);
        std::string cmdStr = directedCmdKey(cmd);
        unpacked.push_back(cmdStr);
        if (isSNRCommand(cmdStr)) unpacked.push_back(formatSNR(num - 31));
    }
    if (pType) *pType = type;
    if (pBits3) *pBits3 = bits3;
    return unpacked;
}

// [3][50][11],[5][3] = 72. Types 5, 6, 7 pass (only 3 and 4 are refused).
StringList unpackCompoundFrame(const std::string& text, uint8_t* pType, uint16_t* pNum, uint8_t* pBits3) {
    StringList unpacked;
    if (text.size() < 12 || qstr::contains(text, ' ')) return unpacked;
    uint8_t packed_8 = 0;
    Bits bits = intToBits(unpack72bits(text, &packed_8), 64);
    uint8_t packed_5 = packed_8 >> 3;
    uint8_t packed_3 = packed_8 & ((1 << 3) - 1);
    uint8_t packed_flag = static_cast<uint8_t>(bitsToInt(mid(bits, 0, 3)));
    if (packed_flag == FrameData || packed_flag == FrameDirected) return unpacked;
    uint64_t packed_callsign = bitsToInt(mid(bits, 3, 50));
    uint16_t packed_11 = static_cast<uint16_t>(bitsToInt(mid(bits, 53, 11)));
    std::string callsign = unpackAlphaNumeric50(packed_callsign);
    uint16_t num = static_cast<uint16_t>((packed_11 << 5) | packed_5);
    if (pType) *pType = packed_flag;
    if (pNum) *pNum = num;
    if (pBits3) *pBits3 = packed_3;
    unpacked.push_back(callsign);
    unpacked.push_back("");
    return unpacked;
}

// [3][28][28][5],[2][6] = 72
StringList unpackDirectedMessage(const std::string& text, uint8_t* pType) {
    StringList unpacked;
    if (text.size() < 12 || qstr::contains(text, ' ')) return unpacked;
    uint8_t extra = 0;
    Bits bits = intToBits(unpack72bits(text, &extra), 64);
    uint8_t packed_flag = static_cast<uint8_t>(bitsToInt(mid(bits, 0, 3)));
    if (packed_flag != FrameDirected) return unpacked;
    uint32_t packed_from = static_cast<uint32_t>(bitsToInt(mid(bits, 3, 28)));
    uint32_t packed_to = static_cast<uint32_t>(bitsToInt(mid(bits, 31, 28)));
    uint8_t packed_cmd = static_cast<uint8_t>(bitsToInt(mid(bits, 59, 5)));
    bool portable_from = ((extra >> 7) & 1) == 1;
    bool portable_to = ((extra >> 6) & 1) == 1;
    extra = extra % 64;
    std::string from = unpackCallsign(packed_from, portable_from);
    std::string to = unpackCallsign(packed_to, portable_to);
    std::string cmd = directedCmdKey(packed_cmd % 32);
    unpacked.push_back(from);
    unpacked.push_back(to);
    unpacked.push_back(cmd);
    if (extra != 0) {
        if (isSNRCommand(cmd))
            unpacked.push_back(formatSNR(static_cast<int>(extra) - 31));
        else
            unpacked.push_back(qstr::arg("%1", extra - 31));
    }
    if (pType) *pType = packed_flag;
    return unpacked;
}

// Normal's data frame: [1 data flag][1 compressed flag][text][0][1...].
std::string unpackDataMessage(const std::string& text) {
    std::string unpacked;
    if (text.size() < 12 || qstr::contains(text, ' ')) return unpacked;
    uint8_t rem = 0;
    uint64_t value = unpack72bits(text, &rem);
    Bits bits = intToBits(value, 64);
    Bits remBits = intToBits(rem, 8);
    bits.insert(bits.end(), remBits.begin(), remBits.end());
    bool isData = bits.at(0);
    if (!isData) return unpacked;
    bits = mid(bits, 1);
    bool compressed = bits.at(0);
    auto it = std::find(bits.rbegin(), bits.rend(), false);
    long long n = it == bits.rend() ? -1 : static_cast<long long>(bits.rend() - it) - 1;  // lastIndexOf(0)
    bits = mid(bits, 1, n - 1);  // n <= 0: a negative length, the rest
    if (compressed)
        unpacked = jsc::decompress(bits);
    else
        unpacked = huffDecode(kHuffTable, bits);
    return unpacked;
}

// The fast submodes' data frame (Data bit set): 72 bits of JSC, then [0][1...]
// (JS8_FAST_DATA_CAN_USE_HUFF 0).
std::string unpackFastDataMessage(const std::string& text) {
    std::string unpacked;
    if (text.size() < 12 || qstr::contains(text, ' ')) return unpacked;
    uint8_t rem = 0;
    uint64_t value = unpack72bits(text, &rem);
    Bits bits = intToBits(value, 64);
    Bits remBits = intToBits(rem, 8);
    bits.insert(bits.end(), remBits.begin(), remBits.end());
    auto it = std::find(bits.rbegin(), bits.rend(), false);
    long long n = it == bits.rend() ? -1 : static_cast<long long>(bits.rend() - it) - 1;
    bits = mid(bits, 0, n);
    unpacked = jsc::decompress(bits);
    return unpacked;
}

}  // namespace varicode

namespace jsc {

const char* word(uint32_t j) { return WORDS + WORD_OFFSETS[j]; }

// jsc.cpp JSC::decompress, b = 4, s = 7, c = 9. The reference keeps base[8]
// on the stack and reads base[k] for k up to 17 (k = the number of 4-bit
// bytes >= 7 before a byte < 7): for k >= 8 it reads whatever the stack
// holds there, which changes from run to run (pointers, under ASLR; seen
// with the reference built as the oracle). Here k >= 8 ends the decode as
// an index past the table does (j >= 262144). A word needs k <= 5, so only
// a corrupt frame gets there.
std::string decompress(const Bits& bitvec) {
    const uint32_t s = 7;
    const uint32_t c = 9;  // pow(2, 4) - s
    uint32_t base[8];
    base[0] = 0;
    base[1] = s;
    base[2] = base[1] + s * c;
    base[3] = base[2] + s * c * c;
    base[4] = base[3] + s * c * c * c;
    base[5] = base[4] + s * c * c * c * c;
    base[6] = base[5] + s * c * c * c * c * c;
    base[7] = base[6] + s * c * c * c * c * c * c;

    std::vector<uint64_t> bytes;
    std::vector<uint32_t> separators;
    int i = 0;
    int count = static_cast<int>(bitvec.size());
    while (i < count) {
        Bits b = qstr::mid(bitvec, i, 4);
        if (b.size() != 4) break;
        uint64_t byte = varicode::bitsToInt(b);
        bytes.push_back(byte);
        i += 4;
        if (byte < s) {
            if (count - i > 0 && bitvec.at(static_cast<size_t>(i))) separators.push_back(static_cast<uint32_t>(bytes.size() - 1));
            i += 1;
        }
    }

    std::string out;
    size_t sep = 0;  // separators.first() is separators[sep]
    uint32_t start = 0;
    const uint32_t nbytes = static_cast<uint32_t>(bytes.size());
    while (start < nbytes) {
        uint32_t k = 0;
        uint32_t j = 0;
        while (start + k < nbytes && bytes[start + k] >= s) {
            j = static_cast<uint32_t>(j * c + (bytes[start + k] - s));
            k++;
        }
        if (j >= size) break;
        if (start + k >= nbytes) break;
        if (k >= 8) break;  // base[k] out of bounds in the reference (see above)
        j = static_cast<uint32_t>(j * s + bytes[start + k] + base[k]);
        if (j >= size) break;
        out += word(j);
        if (sep < separators.size() && separators[sep] == start + k) {
            out += ' ';
            ++sep;
        }
        start = start + (k + 1);
    }
    return out;
}

}  // namespace jsc

std::string baseCallsign(std::string callsign) {
    size_t slash = callsign.find('/');
    if (slash != std::string::npos) {
        long long slash_pos = static_cast<long long>(slash);
        long long right_size = static_cast<long long>(callsign.size()) - slash_pos - 1;
        if (right_size >= slash_pos)
            callsign = qstr::mid(callsign, slash_pos + 1);
        else
            callsign = qstr::left(callsign, slash_pos);
    }
    return qstr::to_upper(callsign);
}

// ---- DecodedText (decodedtext.cpp) ----

namespace {

char submodeChar(int submode) {
    switch (submode) {
    case varicode::JS8CallNormal: return 'A';
    case varicode::JS8CallFast: return 'B';
    case varicode::JS8CallTurbo: return 'C';
    case varicode::JS8CallSlow: return 'E';
    case varicode::JS8CallUltra: return 'I';
    default: return '~';
    }
}

// parts.mid(0, 2) without empty strings, joined with '/'.
std::string buildCompound(const StringList& parts) {
    StringList subset = qstr::mid(parts, 0, 2);
    qstr::remove_all(subset, "");
    return qstr::join(subset, "/");
}

}  // namespace

DecodedText::DecodedText(const std::string& frame, int bits, int submode, bool isLowConfidence, int time,
                         int frequencyOffset, float snr, float dt)
    : frameType_(varicode::FrameUnknown),
      frame_(frame),
      isAlt_(false),
      isHeartbeat_(false),
      isLowConfidence_(isLowConfidence),
      message_(frame_),
      bits_(bits),
      submode_(submode),
      time_(time),
      frequencyOffset_(frequencyOffset),
      snr_(static_cast<int>(snr)),
      dt_(dt) {
    const std::string m = qstr::trimmed(message());
    if (m.size() < 12 || qstr::contains(m, ' ')) return;
    // The reference's unpackStrategies, in order, until one works.
    if (tryUnpackFastData(m)) return;
    if (tryUnpackData(m)) return;
    if (tryUnpackHeartbeat(m)) return;
    if (tryUnpackCompound(m)) return;
    tryUnpackDirected(m);
}

DecodedText::DecodedText(const std::string& frame, int bits, int submode)
    : DecodedText(frame, bits, submode, false, 0, 0, 0.0f, 0.0f) {}

bool DecodedText::tryUnpackFastData(const std::string& m) {
    if ((bits_ & varicode::JS8CallData) != varicode::JS8CallData) return false;
    std::string data = varicode::unpackFastDataMessage(m);
    if (data.empty()) return false;
    message_ = data;
    frameType_ = varicode::FrameData;
    return true;
}

bool DecodedText::tryUnpackData(const std::string& m) {
    if ((bits_ & varicode::JS8CallData) == varicode::JS8CallData) return false;
    std::string data = varicode::unpackDataMessage(m);
    if (data.empty()) return false;
    message_ = data;
    frameType_ = varicode::FrameData;
    return true;
}

bool DecodedText::tryUnpackHeartbeat(const std::string& m) {
    if ((bits_ & varicode::JS8CallData) == varicode::JS8CallData) return false;
    bool isAlt = false;
    uint8_t type = varicode::FrameUnknown;
    uint8_t bits3 = 0;
    const StringList parts = varicode::unpackHeartbeatMessage(m, &type, &isAlt, &bits3);
    if (parts.size() < 2) return false;
    frameType_ = type;
    isHeartbeat_ = true;
    isAlt_ = isAlt;
    extra_ = parts.size() > 2 ? parts[2] : std::string();
    compound_ = buildCompound(parts);
    message_ = compound_ + ": ";
    if (isAlt) {
        message_ += "@ALLCALL " + varicode::cqString(bits3);
    } else {
        const std::string sbits3 = varicode::hbString(bits3);
        message_ += "@HB " + (sbits3 == "HB" ? std::string("HEARTBEAT") : sbits3);
    }
    message_ += ' ' + extra_ + ' ';
    return true;
}

bool DecodedText::tryUnpackCompound(const std::string& m) {
    uint8_t type = varicode::FrameUnknown;
    uint8_t bits3 = 0;
    const StringList parts = varicode::unpackCompoundMessage(m, &type, &bits3);
    if (parts.size() < 2 || (bits_ & varicode::JS8CallData) == varicode::JS8CallData) return false;
    frameType_ = type;
    extra_ = qstr::join(qstr::mid(parts, 2), " ");
    compound_ = buildCompound(parts);
    if (type == varicode::FrameCompound) {
        message_ = compound_ + ": ";
    } else if (type == varicode::FrameCompoundDirected) {
        message_ = compound_ + extra_ + ' ';
        directed_ = {"<....>", compound_};
        StringList rest = qstr::mid(parts, 2);
        directed_.insert(directed_.end(), rest.begin(), rest.end());
    }
    return true;
}

bool DecodedText::tryUnpackDirected(const std::string& m) {
    if ((bits_ & varicode::JS8CallData) == varicode::JS8CallData) return false;
    uint8_t type = varicode::FrameUnknown;
    const StringList parts = varicode::unpackDirectedMessage(m, &type);
    if (parts.empty()) return false;
    switch (parts.size()) {
    case 3:  // directed message          => "0: 12 "
    case 4:  // directed numeric message  => "0: 12 3 "
        message_ = parts[0] + ": " + parts[1] + qstr::join(qstr::mid(parts, 2), " ") + ' ';
        break;
    default:
        message_ = qstr::join(parts, "");
        break;
    }
    directed_ = parts;
    frameType_ = type;
    return true;
}

StringList DecodedText::messageWords() const {
    StringList words;
    words.push_back(message_);
    StringList split = qstr::split(message_, ' ', true);
    words.insert(words.end(), split.begin(), split.end());
    return words;
}

std::string DecodedText::string() const {
    const int hour = time_ / 10000;
    const int minute = time_ % 10000 / 100;
    const int second = time_ % 100;
    std::string s = "%1:%2:%3%4 %5 %6 %7  %8         %9   ";
    s = qstr::arg(s, hour, 2, '0');
    s = qstr::arg(s, minute, 2, '0');
    s = qstr::arg(s, second, 2, '0');
    s = qstr::arg(s, snr_, 3, ' ');
    s = qstr::arg_f(s, dt_, 4, 1, ' ');
    s = qstr::arg(s, frequencyOffset_, 4, ' ');
    s = qstr::arg(s, submodeChar(submode_));
    s = qstr::arg(s, frame_);
    s = qstr::arg(s, bits_);
    return s;
}

std::string quoteField(const std::string& latin1) {
    std::string o = "\"";
    for (unsigned char c : qstr::to_utf8(latin1)) {
        switch (c) {
        case '\\': o += "\\\\"; break;
        case '"': o += "\\\""; break;
        case '\t': o += "\\t"; break;
        case '\n': o += "\\n"; break;
        case '\r': o += "\\r"; break;
        default:
            if (c < 0x20 || c == 0x7f) {
                char b[8];
                std::snprintf(b, sizeof b, "\\x%02x", c);
                o += b;
            } else {
                o += static_cast<char>(c);
            }
        }
    }
    return o + "\"";
}

std::string dtFields(const DecodedText& d) {
    std::string o;
    auto kv = [&](const char* k, const std::string& v) {
        o += '\t';
        o += k;
        o += '=';
        o += v;
    };
    auto list = [](const StringList& l) {
        std::string r = "[";
        for (size_t i = 0; i < l.size(); ++i) {
            if (i) r += ",";
            r += quoteField(l[i]);
        }
        return r + "]";
    };
    char dt[64];
    std::snprintf(dt, sizeof dt, "%.9g", static_cast<double>(d.dt()));
    kv("message", quoteField(d.message()));
    kv("frame", quoteField(d.frame()));
    kv("bits", std::to_string(d.bits()));
    kv("submode", std::to_string(d.submode()));
    kv("frameType", std::to_string(static_cast<int>(d.frameType())));
    kv("frameTypeString", quoteField(varicode::frameTypeString(d.frameType())));
    kv("isHeartbeat", std::to_string(d.isHeartbeat()));
    kv("isAlt", std::to_string(d.isAlt()));
    kv("isCompound", std::to_string(d.isCompound()));
    kv("compoundCall", quoteField(d.compoundCall()));
    kv("isDirectedMessage", std::to_string(d.isDirectedMessage()));
    kv("directedMessage", list(d.directedMessage()));
    kv("extra", quoteField(d.extra()));
    kv("isLowConfidence", std::to_string(d.isLowConfidence()));
    kv("time", std::to_string(d.time()));
    kv("snr", std::to_string(d.snr()));
    kv("dt", dt);
    kv("frequencyOffset", std::to_string(d.frequencyOffset()));
    kv("messageWords", list(d.messageWords()));
    kv("string", quoteField(d.string()));
    return o;
}

}  // namespace skimmer::js8
