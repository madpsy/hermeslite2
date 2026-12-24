// JS8Call's receive-side message assembly (js8_assembler.h). The code is
// the oracle's assemble.cpp (mainwindow.cpp's, verbatim but for the lines
// it marks ORACLE:) in the reference's order and names, Qt replaced:
// QString by Latin-1 std::string (js8_qstr.h), QMap by std::map (the same
// key order), QQueue by std::deque, QDateTime by UTC ms (NO_TIME invalid),
// QTextEdit by RxWindow; every other difference is marked SKIMMER:.
//
// Contains JS8Call code (GPLv3; mainwindow.cpp (C) 2018
// Jordan Sherer <kn4crd@gmail.com>, after WSJT-X).
#include "js8_assembler.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <functional>
#include <set>
#include <sstream>
#include <stdexcept>

#include "js8_stream.h"

namespace skimmer::js8 {

namespace asmtext {

std::string to_utf8(const std::string& s) {
    std::string o;
    o.reserve(s.size() + 8);
    for (unsigned char c : s) {
        if (c == static_cast<unsigned char>(EOT))
            o += "\xE2\x99\xA2";
        else if (c == static_cast<unsigned char>(ELLIPSIS))
            o += "\xE2\x80\xA6";
        else if (c == static_cast<unsigned char>(LINE_SEP))
            o += "\xE2\x80\xA8";
        else if (c < 0x80)
            o += static_cast<char>(c);
        else {
            o += static_cast<char>(0xC0 | (c >> 6));
            o += static_cast<char>(0x80 | (c & 0x3F));
        }
    }
    return o;
}

std::string quote(const std::string& s) {
    std::string o = "\"";
    for (unsigned char c : to_utf8(s)) {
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

}  // namespace asmtext

namespace {

using qstr::arg;

// QDateTime::secsTo (Qt 6.4): the ms difference truncated towards zero; 0
// if either is invalid.
int64_t secsTo(int64_t from, int64_t to) {
    if (from == NO_TIME || to == NO_TIME) return 0;
    return (to - from) / 1000;
}
// qMin/qMax of QDateTimes: an invalid one is less than any valid one
// (NO_TIME is INT64_MIN, so plain comparison).
int64_t qMin(int64_t a, int64_t b) { return b < a ? b : a; }
int64_t qMax(int64_t a, int64_t b) { return a < b ? b : a; }
bool isValid(int64_t t) { return t != NO_TIME; }

// QDateTime::time().toString(): "HH:mm:ss" ("" for an invalid time).
std::string timeString(int64_t t) {
    if (!isValid(t)) return std::string();
    return format_utc(t).substr(11, 8);
}

// since(), mainwindow.cpp:121-130.
std::string since(int64_t time, int64_t now) {
    auto const delta = secsTo(time, now);
    if (delta >= 60 * 60 * 24) return arg(std::string("%1d"), static_cast<long long>(delta / (60 * 60 * 24)));
    else if (delta >= 60 * 60) return arg(std::string("%1h"), static_cast<long long>(delta / (60 * 60)));
    else if (delta >= 60) return arg(std::string("%1m"), static_cast<long long>(delta / (60)));
    else if (delta >= 15) return arg(std::string("%1s"), static_cast<long long>(delta - (delta % 15)));
    else return std::string("now");
}

// mainwindow.cpp:3730-3739.
std::vector<int> generateOffsets(int minOffset, int maxOffset) {
    std::vector<int> offsets;
    // TODO: these offsets aren't ordered correctly...
    for (int i = minOffset; i <= maxOffset; i++) {
        offsets.push_back(i);
    }
    return offsets;
}

// APRSISClient.cpp:198-211: QRegularExpression("[/](?<ssid>(\\d+))"), the
// first match: a '/' and the digits after it (\d: Unicode digits, of which
// Latin-1 has only 0-9).
std::string replaceCallsignSuffixWithSSID(std::string call, const std::string& base) {
    if (call != base) {
        bool matched = false;
        std::string ssid;
        for (size_t i = 0; i + 1 < call.size(); ++i) {
            if (call[i] != '/' || !(call[i + 1] >= '0' && call[i + 1] <= '9')) continue;
            size_t e = i + 1;
            while (e < call.size() && call[e] >= '0' && call[e] <= '9') ++e;
            ssid = call.substr(i + 1, e - i - 1);
            matched = true;
            break;
        }
        if (matched) {
            call = base + "-" + ssid;
        } else {
            call = base;
        }
    }
    return call;
}

// The relay branch's two patterns (mainwindow.cpp 8913 and 9570) as
// backtracking matchers in PCRE's order (greedy, optional groups tried
// with their content first), ASCII \b and \s (QRegularExpression without
// UseUnicodePropertiesOption). Their common callsign part:
//   \b(?<prefix>[A-Z0-9]{1,4}\/)?(?<base>([0-9A-Z])?([0-9A-Z])([0-9])([A-Z])?([A-Z])?([A-Z])?)(?<suffix>\/[A-Z0-9]{1,4})?
// k is the rest of the pattern, given the position after this part.
namespace relayre {
using Cont = std::function<bool(size_t)>;
bool word(unsigned char c) { return (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_'; }
bool boundary(const std::string& s, size_t p) {
    bool a = p > 0 && p <= s.size() && word(static_cast<unsigned char>(s[p - 1]));
    bool b = p < s.size() && word(static_cast<unsigned char>(s[p]));
    return a != b;
}
bool space(unsigned char c) { return c == ' ' || (c >= '\t' && c <= '\r'); }
bool digit(unsigned char c) { return c >= '0' && c <= '9'; }
bool upper(unsigned char c) { return c >= 'A' && c <= 'Z'; }
bool updig(unsigned char c) { return digit(c) || upper(c); }
// A character class repeated min..max times, greedily.
bool rep(const std::string& s, size_t p, int mn, int mx, bool (*in)(unsigned char), const Cont& k) {
    int n = 0;
    while (n < mx && p + n < s.size() && in(static_cast<unsigned char>(s[p + n]))) ++n;
    for (; n >= mn; --n)
        if (k(p + n)) return true;
    return false;
}
bool callsign(const std::string& s, size_t p, const Cont& k) {
    if (!boundary(s, p)) return false;
    Cont base = [&](size_t q) {
        return rep(s, q, 0, 1, updig, [&](size_t a) {
            return rep(s, a, 1, 1, updig, [&](size_t b) {
                return rep(s, b, 1, 1, digit, [&](size_t c) {
                    return rep(s, c, 0, 1, upper, [&](size_t d) {
                        return rep(s, d, 0, 1, upper, [&](size_t e) {
                            return rep(s, e, 0, 1, upper, [&](size_t f) {
                                // (?<suffix>\/[A-Z0-9]{1,4})?
                                if (f < s.size() && s[f] == '/' && rep(s, f + 1, 1, 4, updig, k)) return true;
                                return k(f);
                            });
                        });
                    });
                });
            });
        });
    };
    // (?<prefix>[A-Z0-9]{1,4}\/)?
    if (rep(s, p, 1, 4, updig, [&](size_t a) { return a < s.size() && s[a] == '/' && base(a + 1); })) return true;
    return base(p);
}
// callToPattern ^(?<callsign>\b...(?<type>[> ]))\b: hasMatch().
bool callTo(const std::string& s) {
    return callsign(s, 0, [&](size_t q) { return q < s.size() && (s[q] == '>' || s[q] == ' ') && boundary(s, q + 1); });
}
// callDePattern \s([*]DE[*]|VIA)\s(?<callsign>...)\b: globalMatch()'s
// "callsign" captures, in order.
StringList callDe(const std::string& s) {
    StringList out;
    size_t from = 0;
    while (from <= s.size()) {
        bool found = false;
        for (size_t p = from; p < s.size() && !found; ++p) {
            if (!space(static_cast<unsigned char>(s[p]))) continue;
            for (const char* alt : {"*DE*", "VIA"}) {
                size_t l = std::strlen(alt);
                if (s.compare(p + 1, l, alt) != 0) continue;
                size_t c0 = p + 1 + l;
                if (!(c0 < s.size() && space(static_cast<unsigned char>(s[c0])))) continue;
                size_t cs = c0 + 1, ce = 0;
                if (callsign(s, cs, [&](size_t q) {
                        if (!boundary(s, q)) return false;
                        ce = q;
                        return true;
                    })) {
                    out.push_back(s.substr(cs, ce - cs));
                    from = ce;  // never an empty match
                    found = true;
                    break;
                }
            }
        }
        if (!found) break;
    }
    return out;
}
}  // namespace relayre

// Radio::frequency_MHz_string: QLocale().toString(f / 1e6, 'f', 6). SKIMMER:
// below 1000 MHz there is no group separator to add, so the C locale's
// QString::arg form is the same.
std::string frequency_MHz_string(uint64_t f) { return qstr::arg_f(std::string("%1"), f / 1.e6, 0, 6); }

// Checksums over text that may hold the idle marker (or EOT): hashed as
// UTF-8 of the real characters, as Varicode::checksum*Valid hash
// QString::toLocal8Bit().
bool checksum16Valid(const std::string& checksum, const std::string& input) {
    return varicode::pack16bits(varicode::crc16Kermit(asmtext::to_utf8(input))) == checksum;
}
bool checksum32Valid(const std::string& checksum, const std::string& input) {
    return varicode::pack32bits(varicode::crc32Bzip2(asmtext::to_utf8(input))) == checksum;
}

}  // namespace

/******************************************************************************/
// RxWindow: the QTextDocument edits the RX window makes.
/******************************************************************************/

namespace {

// QChar::isSpace on the window's characters (U+2028, U+2029 are spaces).
bool docSpace(unsigned char c) { return qstr::is_space(c) || c == 0x82 || c == 0x83; }

// QChar::foldCase on Latin-1 (and the three others, which fold to
// themselves): QString's case-insensitive compare.
unsigned char fold(unsigned char c) {
    if (c >= 'A' && c <= 'Z') return static_cast<unsigned char>(c + 32);
    if (c >= 0xC0 && c <= 0xDE && c != 0xD7) return static_cast<unsigned char>(c + 32);
    return c;
}

bool matchAt(const std::string& text, size_t at, const std::string& needle) {
    for (size_t k = 0; k < needle.size(); ++k)
        if (fold(static_cast<unsigned char>(text[at + k])) != fold(static_cast<unsigned char>(needle[k]))) return false;
    return true;
}

// findInBlock's text: QTextBlock::text() with nbsp read as a space.
std::string searchText(const std::string& block) {
    std::string t = block;
    std::replace(t.begin(), t.end(), '\xA0', ' ');
    return t;
}

}  // namespace

// QTextDocument::find(needle, cursor at End, FindBackward): from position
// end-1, block by block back (QString::lastIndexOf from the offset, which
// in the last block takes in every match).
bool RxWindow::findBackwardFromEnd(const std::string& needle, Pos& at) const {
    if (needle.empty()) return false;
    long long total = 0;
    for (size_t i = 0; i < blocks_.size(); ++i) total += static_cast<long long>(blocks_[i].size()) + (i ? 1 : 0);
    long long pos = total - 1;
    if (pos < 0) return false;
    // blocksFind(pos): the block whose text or separator holds pos.
    int b = 0;
    long long bpos = 0;
    for (; b < static_cast<int>(blocks_.size()); ++b) {
        const long long len = static_cast<long long>(blocks_[b].size());
        if (pos <= bpos + len) break;
        bpos += len + 1;
    }
    long long offset = pos - bpos;
    if (offset == static_cast<long long>(blocks_[b].size())) --offset;  // skip end-of-paragraph
    for (; b >= 0; --b) {
        if (offset >= 0) {
            const std::string text = searchText(blocks_[b]);
            if (offset <= static_cast<long long>(text.size()) && text.size() >= needle.size()) {
                long long from = std::min<long long>(offset, static_cast<long long>(text.size() - needle.size()));
                for (long long i = from; i >= 0; --i) {
                    if (matchAt(text, static_cast<size_t>(i), needle)) {
                        at = {b, static_cast<int>(i)};
                        return true;
                    }
                }
            }
        }
        if (b > 0) offset = static_cast<long long>(blocks_[b - 1].size()) - 1;  // block.length() - 2
    }
    return false;
}

// QTextDocument::find(needle) from position 0 forward.
bool RxWindow::findForward(const std::string& needle, Pos& at) const {
    if (needle.empty()) return false;
    for (int b = 0; b < static_cast<int>(blocks_.size()); ++b) {
        const std::string text = searchText(blocks_[b]);
        if (text.size() < needle.size()) continue;
        for (size_t i = 0; i + needle.size() <= text.size(); ++i) {
            if (matchAt(text, i, needle)) {
                at = {b, static_cast<int>(i)};
                return true;
            }
        }
    }
    return false;
}

// QTextCursor::deletePreviousChar with no selection: the character before
// the cursor, a block separator (joining two blocks) included.
void RxWindow::deletePreviousChar(Pos& c) {
    if (c.col > 0) {
        blocks_[c.block].erase(static_cast<size_t>(c.col - 1), 1);
        --c.col;
    } else if (c.block > 0) {
        const int prevLen = static_cast<int>(blocks_[c.block - 1].size());
        blocks_[c.block - 1] += blocks_[c.block];
        blocks_.erase(blocks_.begin() + c.block);
        --c.block;
        c.col = prevLen;
    }
}

// QTextCursor::insertText: "\r\n", "\r" and "\n" start a new block.
RxWindow::Pos RxWindow::insertText(Pos c, const std::string& text) {
    for (size_t i = 0; i < text.size(); ++i) {
        char ch = text[i];
        if (ch == '\r' && i + 1 < text.size() && text[i + 1] == '\n') ch = text[++i];
        if (ch == '\n' || ch == '\r') {
            std::string rest = blocks_[c.block].substr(static_cast<size_t>(c.col));
            blocks_[c.block].erase(static_cast<size_t>(c.col));
            blocks_.insert(blocks_.begin() + c.block + 1, rest);
            ++c.block;
            c.col = 0;
        } else {
            blocks_[c.block].insert(static_cast<size_t>(c.col), 1, ch);
            ++c.col;
        }
    }
    return c;
}

// QTextCursor::insertHtml of the line writeMessageTextToUI makes, at c:
// text is what was put through toHtmlEscaped, "\n" -> "<br/>" and "  " ->
// "&nbsp;&nbsp;", so the HTML holds only the entities those make and
// <br/>; QTextHtmlImporter turns it into characters (<br/> a line
// separator, &nbsp; a non-breaking space) and collapses white space (a
// space, \t-\r or NEL after another or after a <br/> is dropped, the rest
// read as a space; nbsp is not white space).
RxWindow::Pos RxWindow::insertHtmlLine(Pos c, const std::string& html) {
    enum { Preserve, Remove } compress = Remove;
    std::string out;
    for (size_t i = 0; i < html.size();) {
        unsigned char ch = static_cast<unsigned char>(html[i]);
        if (ch == '<') {  // "<br/>"
            i += 5;
            out += asmtext::LINE_SEP;
            compress = Remove;
            continue;
        }
        if (ch == '&') {
            const size_t semi = html.find(';', i);
            const std::string ent = html.substr(i + 1, semi - i - 1);
            i = semi + 1;
            ch = ent == "amp" ? '&' : ent == "lt" ? '<' : ent == "gt" ? '>' : ent == "quot" ? '"' : 0xA0;
        } else {
            ++i;
        }
        if (ch != 0xA0 && qstr::is_space(ch)) {
            if (compress == Remove) continue;
            compress = Remove;
            ch = ' ';
        } else {
            compress = Preserve;
        }
        out += static_cast<char>(ch);
    }
    blocks_[c.block].insert(static_cast<size_t>(c.col), out);
    c.col += static_cast<int>(out.size());
    return c;
}

// mainwindow.cpp:5083-5143, minus highlightBlock (fonts and colours).
int RxWindow::writeMessageTextToUI(const std::string& time, const std::string& text_in, int freq, int block,
                                   const std::string& eot) {
    std::string text = text_in;
    Pos c{0, 0};

    // find an existing block (that does not contain an EOT marker)
    bool found = false;
    if (block != -1) {
        // findBlockByNumber: an invalid block (past the end) is at position 0.
        const int b = block >= 0 && block < static_cast<int>(blocks_.size()) ? block : 0;
        const std::string blockText = blocks_[b];
        c = {b, static_cast<int>(blocks_[b].size())};  // EndOfBlock

        if (!qstr::contains(blockText, eot)) {
            found = true;
        }
    }

    if (!found) {
        c = {static_cast<int>(blocks_.size()) - 1, static_cast<int>(blocks_.back().size())};  // End
        if (blocks_.back().size() + 1 > 1) {
            blocks_.emplace_back();  // insertBlock
            c = {c.block + 1, 0};
        }
    }

    // fixup duplicate acks
    Pos tc;
    if (findForward(text, tc) && blocks_[tc.block].compare(static_cast<size_t>(tc.col), text.size(), text) == 0 &&
        (qstr::contains(text, " ACK ") || qstr::contains(text, " HEARTBEAT SNR "))) {
        // select(BlockUnderCursor): the block and the separator before it.
        std::string sel;
        if (!blocks_[tc.block].empty()) sel = (tc.block > 0 ? std::string(1, '\x83') : std::string()) + blocks_[tc.block];
        size_t a = 0, e = sel.size();
        while (a < e && docSpace(static_cast<unsigned char>(sel[a]))) ++a;
        while (e > a && docSpace(static_cast<unsigned char>(sel[e - 1]))) --e;
        if (qstr::starts_with(sel.substr(a, e - a), time)) {
            return tc.block;
        }
    }

    if (found) {
        c = insertText(c, text);
    } else {
        std::string esc;  // toHtmlEscaped
        for (char ch : text) {
            if (ch == '<') esc += "&lt;";
            else if (ch == '>') esc += "&gt;";
            else if (ch == '&') esc += "&amp;";
            else if (ch == '"') esc += "&quot;";
            else esc += ch;
        }
        std::string t;  // replace("\n", "<br/>")
        for (char ch : esc) {
            if (ch == '\n') t += "<br/>";
            else t += ch;
        }
        text.clear();  // replace("  ", "&nbsp;&nbsp;")
        for (size_t i = 0; i < t.size(); ++i) {
            if (t[i] == ' ' && i + 1 < t.size() && t[i + 1] == ' ') {
                text += "&nbsp;&nbsp;";
                ++i;
            } else {
                text += t[i];
            }
        }
        blocks_.insert(blocks_.begin() + c.block + 1, blocks_[c.block].substr(static_cast<size_t>(c.col)));  // insertBlock
        blocks_[c.block].erase(static_cast<size_t>(c.col));
        c = {c.block + 1, 0};
        c = insertHtmlLine(c, arg(arg(arg(std::string("%1 - (%2) - %3"), time), freq), text));
    }

    return c.block;
}

// processCommandActivity 8742-8762: the cursor to the end, find(time,
// FindBackward), and if found: StartOfBlock, EndOfBlock kept, the
// selection removed, deletePreviousChar twice.
bool RxWindow::deleteLastLineWith(const std::string& time) {
    Pos at;
    if (!findBackwardFromEnd(time, at)) return false;
    blocks_[at.block].clear();
    Pos c{at.block, 0};
    deletePreviousChar(c);
    deletePreviousChar(c);
    return true;
}

/******************************************************************************/
// Assembler
/******************************************************************************/

std::size_t Assembler::FrameCacheKeyHash::operator()(const std::pair<int, std::string>& k) const noexcept {
    // SKIMMER: any hash (the cache is only found, inserted into and erased from).
    std::size_t const h1 = std::hash<int>{}(k.first);
    std::size_t const h2 = std::hash<std::string>{}(k.second);
    return h1 ^ (h2 + 0x9e3779b9 + (h1 << 6) + (h1 >> 2));
}

Assembler::Assembler(AssemblerConfig config, Listener* listener)
    : config_(std::move(config)), out_(listener), m_secBandChanged(config_.band_changed_ms / 1000) {}

std::string Assembler::my_grid() const { return qstr::trimmed(config_.my_grid); }

bool Assembler::inGroups(const std::string& s) const {
    return std::find(config_.my_groups.begin(), config_.my_groups.end(), s) != config_.my_groups.end();
}

bool Assembler::blacklisted(const std::string& call) const {
    auto const& bl = config_.spot_blacklist;
    return std::find(bl.begin(), bl.end(), call) != bl.end() ||
           std::find(bl.begin(), bl.end(), baseCallsign(call)) != bl.end();
}

void Assembler::set_dial(int dial, int64_t now_ms) {
    now_ = now_ms;
    if (dial != config_.dial) {
        config_.dial = dial;
        m_secBandChanged = now_ms / 1000;
    }
}

void Assembler::decode_started(int64_t now_ms) {
    now_ = now_ms;
    // decodeStart() -> decodeBusy(true) (3662): m_decoderBusyFreq = dialFrequency();
    m_decoderBusyFreq = dialFrequency();
}

// decodeDone() (3680-3685): the dedupe-cache part.
void Assembler::decode_done(int64_t now_ms) {
    now_ = now_ms;
    for (auto it = m_messageDupeCache.begin(); it != m_messageDupeCache.end();) {
        if (secsTo(it->second, now_) > static_cast<int64_t>(submode::period(it->first.first)))
            it = m_messageDupeCache.erase(it);
        else
            ++it;
    }
}

// processDecodeEvent(), the Decoded branch (3834-4171).
bool Assembler::decoded(const event::Decoded& e, int64_t now_ms) {
    now_ = now_ms;
    DecodedText decodedtext(e);
    std::pair<int, std::string> dedupeKey(decodedtext.submode(), decodedtext.frame());

    if (auto const it = m_messageDupeCache.find(dedupeKey); it != m_messageDupeCache.end()) {
        if (secsTo(it->second, now_) < 0.5 * submode::period(decodedtext.submode())) {
            out().dup({now_, e, decodedtext, it->second});
            return false;
        }
    }
    // ORACLE: the auto-sync drift block is skipped (shouldAutoSyncSubmode false).

    // if the frame is valid, cache it!
    m_messageDupeCache.insert_or_assign(dedupeKey, now_);

    // log valid frames to ALL.txt (and correct their timestamp format)
    auto freq = dialFrequency();

    // if we changed frequencies, use the old frequency that we started the decode with
    if (m_decoderBusyFreq != freq) {
        freq = m_decoderBusyFreq;
    }

    auto date = format_utc(now_).substr(0, 10);
    // ORACLE: writeAllTxt(date + " " + decodedtext.string() + " " + decodedtext.message()) as FRAME
    out().frame({now_, decodedtext, date + " " + decodedtext.string() + " " + decodedtext.message()});

    ActivityDetail d = {};
    CallDetail cd = {};
    CommandDetail cmd = {};
    CallDetail td = {};

    // Parse General Activity
    bool shouldParseGeneralActivity = true;
    if (shouldParseGeneralActivity && !decodedtext.messageWords().empty()) {
        int offset = decodedtext.frequencyOffset();

        if (!m_bandActivity.count(offset)) {
            int const range = submode::rxThreshold(decodedtext.submode());

            std::vector<int> offsets = generateOffsets(offset - range, offset + range);

            for (int prevOffset : offsets) {
                if (!m_bandActivity.count(prevOffset)) {
                    continue;
                }
                auto moved = m_bandActivity[prevOffset];
                m_bandActivity[offset] = moved;
                m_bandActivity.erase(prevOffset);
                out().bandMove({now_, prevOffset, offset});  // ORACLE: output
                break;
            }
        }

        d.isLowConfidence = decodedtext.isLowConfidence();
        d.isCompound = decodedtext.isCompound();
        d.isDirected = decodedtext.isDirectedMessage();
        d.bits = decodedtext.bits();
        d.dial = freq;
        d.offset = offset;
        d.text = decodedtext.message();
        d.utcTimestamp = now_;
        d.snr = decodedtext.snr();
        d.isBuffered = false;
        d.submode = decodedtext.submode();
        d.tdrift = decodedtext.dt();  // ORACLE: auto sync off

        // if we have any "first" frame, and a buffer is already established, clear it...
        int prevBufferOffset = -1;
        if (((d.bits & varicode::JS8CallFirst) == varicode::JS8CallFirst) &&
            hasExistingMessageBuffer(decodedtext.submode(), d.offset, true, &prevBufferOffset)) {
            Buffer b(now_, Buffer::ClearFirst);
            b.offset = d.offset;
            b.prev = prevBufferOffset;
            out().buffer(b);  // ORACLE: qDebug
            m_messageBuffer.erase(d.offset);
        }

        // if we have a data frame, and a message buffer has been established, buffer it...
        if (hasExistingMessageBuffer(decodedtext.submode(), d.offset, true, &prevBufferOffset) &&
            !decodedtext.isCompound() && !decodedtext.isDirectedMessage()) {
            Buffer b(now_, Buffer::Data);
            b.offset = d.offset;
            b.bits = d.bits;
            b.text = d.text;
            out().buffer(b);  // ORACLE: qDebug
            d.isBuffered = true;
            m_messageBuffer[d.offset].msgs.push_back(d);
            // TODO: incremental display if it's "to" me.
        }

        m_rxActivityQueue.push_back(d);
        m_bandActivity[offset].push_back(d);
        while (m_bandActivity[offset].size() > 10) {
            m_bandActivity[offset].erase(m_bandActivity[offset].begin());
        }
    }

    // Process compound callsign commands (put them in cache)"
    bool shouldProcessCompound = true;
    if (shouldProcessCompound && decodedtext.isCompound() && !decodedtext.isDirectedMessage()) {
        cd.call = decodedtext.compoundCall();
        cd.grid = decodedtext.extra();  // compound calls via pings may contain grid...
        cd.snr = decodedtext.snr();
        cd.dial = freq;
        cd.offset = decodedtext.frequencyOffset();
        cd.utcTimestamp = now_;
        cd.bits = decodedtext.bits();
        cd.submode = decodedtext.submode();
        cd.tdrift = decodedtext.dt();  // ORACLE: auto sync off

        // Only respond to HEARTBEATS...remember that CQ messages are "Alt" pings
        if (decodedtext.isHeartbeat()) {
            if (decodedtext.isAlt()) {
                // this is a cq with a standard or compound call, ala "KN4CRD/P: @ALLCALL CQ CQ CQ"
                cd.cqTimestamp = now_;

                // convert CQ to a directed command and process...
                cmd.from = cd.call;
                cmd.to = "@ALLCALL";
                cmd.cmd = " CQ";
                cmd.snr = cd.snr;
                cmd.bits = cd.bits;
                cmd.grid = cd.grid;
                cmd.dial = cd.dial;
                cmd.offset = cd.offset;
                cmd.utcTimestamp = cd.utcTimestamp;
                cmd.tdrift = cd.tdrift;
                cmd.submode = cd.submode;
                cmd.text = decodedtext.message();

                // TODO: check bits so we only auto respond to "finished" cqs
                m_rxCommandQueue.push_back(cmd);
                out().hbCq({now_, true, cmd});  // ORACLE: output

                // since this is no longer processed here we omit logging it here.
                // if we change this behavior, we'd change this back to logging here.
                // logCallActivity(cd, true);

                // notification for cq
                // ORACLE: tryNotify("cq");
            } else {
                // convert HEARTBEAT to a directed command and process...
                cmd.from = cd.call;
                cmd.to = "@HB";
                cmd.cmd = " HEARTBEAT";
                cmd.snr = cd.snr;
                cmd.bits = cd.bits;
                cmd.grid = cd.grid;
                cmd.dial = cd.dial;
                cmd.offset = cd.offset;
                cmd.utcTimestamp = cd.utcTimestamp;
                cmd.tdrift = cd.tdrift;
                cmd.submode = cd.submode;

                // TODO: check bits so we only auto respond to "finished" heartbeats
                m_rxCommandQueue.push_back(cmd);
                out().hbCq({now_, false, cmd});  // ORACLE: output

                // notification for hb
                // ORACLE: tryNotify("hb");
            }
        } else {
            hasExistingMessageBuffer(cd.submode, cd.offset, true, nullptr);
            m_messageBuffer[cd.offset].compound.push_back(cd);
            out().compound({now_, cd, static_cast<int>(m_messageBuffer[cd.offset].compound.size())});  // ORACLE: output
        }
    }

    // Parse commands
    // KN4CRD K1JT ?
    bool shouldProcessDirected = true;
    if (shouldProcessDirected && decodedtext.isDirectedMessage()) {
        auto parts = decodedtext.directedMessage();

        cmd.from = parts.at(0);
        cmd.to = parts.at(1);
        cmd.cmd = parts.at(2);
        cmd.dial = freq;
        cmd.offset = decodedtext.frequencyOffset();
        cmd.snr = decodedtext.snr();
        cmd.utcTimestamp = now_;
        cmd.bits = decodedtext.bits();
        cmd.extra = parts.size() > 2 ? qstr::join(qstr::mid(parts, 3), " ") : "";
        cmd.submode = decodedtext.submode();
        cmd.tdrift = decodedtext.dt();  // ORACLE: auto sync off

        // if the command is a buffered command and its not the last frame OR we have from or to in a separate message (compound call)
        if ((varicode::isCommandBuffered(cmd.cmd) && (cmd.bits & varicode::JS8CallLast) != varicode::JS8CallLast) ||
            cmd.from == "<....>" || cmd.to == "<....>") {
            Buffer b(now_, Buffer::Cmd);
            b.offset = cmd.offset;
            b.from = cmd.from;
            b.to = cmd.to;
            b.cmd = cmd.cmd;
            b.extra = cmd.extra;
            b.bits = cmd.bits;
            out().buffer(b);  // ORACLE: qDebug

            // log complete buffered callsigns immediately
            if (cmd.from != "<....>" && cmd.to != "<....>") {
                CallDetail cmdcd = {};
                cmdcd.call = cmd.from;
                cmdcd.bits = cmd.bits;
                cmdcd.snr = cmd.snr;
                cmdcd.dial = cmd.dial;
                cmdcd.offset = cmd.offset;
                cmdcd.utcTimestamp = cmd.utcTimestamp;
                cmdcd.ackTimestamp = cmd.to == my_callsign() ? cmd.utcTimestamp : NO_TIME;
                cmdcd.tdrift = cmd.tdrift;
                cmdcd.submode = cmd.submode;
                logCallActivity(cmdcd, false);
                logHeardGraph(cmd.from, cmd.to);
            }

            // merge any existing buffer to this frequency
            hasExistingMessageBuffer(cmd.submode, cmd.offset, true, nullptr);

            if (cmd.to == my_callsign()) {
                d.shouldDisplay = true;
            }

            m_messageBuffer[cmd.offset].cmd = cmd;
            m_messageBuffer[cmd.offset].msgs.clear();
        } else {
            m_rxCommandQueue.push_back(cmd);
        }

        // check to see if this is a station we've heard 3rd party
        bool shouldCaptureThirdPartyCallsigns = false;
        if (shouldCaptureThirdPartyCallsigns && baseCallsign(cmd.to) != baseCallsign(my_callsign())) {
            int snr = -100;
            if (parts.size() == 4) {
                snr = std::atoi(parts.at(3).c_str());  // SKIMMER: never reached (QString::toInt)
            }

            td.through = cmd.from;
            td.call = cmd.to;
            td.grid = "";
            td.snr = snr;
            td.dial = cmd.dial;
            td.offset = cmd.offset;
            td.utcTimestamp = cmd.utcTimestamp;
            td.tdrift = cmd.tdrift;
            td.submode = cmd.submode;
            logCallActivity(td, true);
            logHeardGraph(cmd.from, cmd.to);
        }
    }
    return true;
}

// mainwindow.cpp:4192-4215.
bool Assembler::hasExistingMessageBuffer(int submode, int offset, bool drift, int* pPrevOffset) {
    if (m_messageBuffer.count(offset)) {
        if (pPrevOffset) *pPrevOffset = offset;
        return true;
    }

    int const range = submode::rxThreshold(submode);

    std::vector<int> offsets = generateOffsets(offset - range, offset + range);

    for (int prevOffset : offsets) {
        if (!m_messageBuffer.count(prevOffset)) {
            continue;
        }

        if (drift) {
            auto moved = m_messageBuffer[prevOffset];
            m_messageBuffer[offset] = moved;
            m_messageBuffer.erase(prevOffset);
            Buffer b(now_, Buffer::Move);
            b.prev = prevOffset;
            b.offset = offset;
            out().buffer(b);  // ORACLE: output
        }

        if (pPrevOffset) *pPrevOffset = prevOffset;
        return true;
    }

    return false;
}

// mainwindow.cpp:4236-4276.
void Assembler::logCallActivity(CallDetail d, bool spot) {
    // don't log empty calls
    if (qstr::trimmed(d.call).empty()) {
        return;
    }

    // don't log relay calls
    if (qstr::contains(d.call, '>')) {
        return;
    }

    bool isNew = false;  // ORACLE: output
    if (m_callActivity.count(d.call)) {
        // update (keep grid)
        CallDetail old = m_callActivity[d.call];
        if (d.grid.empty() && !old.grid.empty()) {
            d.grid = old.grid;
        }
        if (!isValid(d.ackTimestamp) && isValid(old.ackTimestamp)) {
            d.ackTimestamp = old.ackTimestamp;
        }
        if (!isValid(d.cqTimestamp) && isValid(old.cqTimestamp)) {
            d.cqTimestamp = old.cqTimestamp;
        }
        m_callActivity[d.call] = d;
    } else {
        // create
        m_callActivity[d.call] = d;
        isNew = true;

        // notification of old and new callsigns
        // ORACLE: tryNotify("call_old"/"call_new") (logbook lookup)
    }

    out().call({now_, d, spot, isNew});  // ORACLE: output

    // enqueue for spotting to psk reporter
    if (spot) {
        m_rxCallQueue.push_back(d);
    }
}

// mainwindow.cpp:4278-4312.
void Assembler::logHeardGraph(const std::string& from, const std::string& to) {
    auto my_callsign = this->my_callsign();

    out().heard({now_, from, to, my_callsign});  // ORACLE: output

    // hearing
    m_heardGraphOutgoing[my_callsign].insert(from);

    // heard by
    m_heardGraphIncoming[from].insert(my_callsign);

    if (to == "@ALLCALL") {
        return;
    }

    // hearing
    m_heardGraphOutgoing[from].insert(to);

    // heard by
    m_heardGraphIncoming[to].insert(from);
}

// mainwindow.cpp:4322-4335. ORACLE: Q_EMIT spotClientEnqueueSpot -> SPOT's nets.
bool Assembler::spotReport(const std::string& callsign) const {
    if (!config_.spot_to_reporting_networks || blacklisted(callsign)) return false;
    return true;
}

// mainwindow.cpp:4337-4362. ORACLE: Q_EMIT spotClientEnqueueCmd -> output.
void Assembler::spotCmd(const CommandDetail& cmd) {
    if (!config_.spot_to_reporting_networks || blacklisted(cmd.from)) return;

    std::string cmdStr = cmd.cmd;

    if (!qstr::trimmed(cmdStr).empty()) {
        cmdStr = varicode::lstrip(cmd.cmd);
    }

    out().spotCmd({now_, cmdStr, cmd});
}

// mainwindow.cpp:4365-4381. ORACLE: emit aprsClientEnqueueThirdParty -> output.
void Assembler::spotAprsCmd(const CommandDetail& cmd) {
    if (!config_.spot_to_reporting_networks) return;
    if (!spot_to_aprs()) return;
    if (blacklisted(cmd.from)) return;

    if (cmd.cmd != " CMD") return;

    auto by_call = replaceCallsignSuffixWithSSID(my_callsign(), baseCallsign(my_callsign()));
    auto from_call = replaceCallsignSuffixWithSSID(cmd.from, baseCallsign(cmd.from));

    out().aprsCmd({now_, by_call, from_call, cmd.text});
}

// mainwindow.cpp:4383-4402. ORACLE: emit aprsClientEnqueueSpot -> output.
void Assembler::spotAprsGrid(int dial, int offset, int snr, const std::string& callsign, const std::string& grid) {
    if (!config_.spot_to_reporting_networks) return;
    if (!spot_to_aprs()) return;
    if (blacklisted(callsign)) return;
    if (grid.size() < 4) return;

    uint64_t frequency = static_cast<uint64_t>(static_cast<int64_t>(dial + offset));  // Radio::Frequency

    auto comment = arg(arg(std::string("%1MHz %2dB"), frequency_MHz_string(frequency)), varicode::formatSNR(snr));
    if (qstr::contains(callsign, '/')) {
        comment = arg(arg(std::string("%1 %2"), callsign), comment);
    }

    auto by_call = replaceCallsignSuffixWithSSID(my_callsign(), baseCallsign(my_callsign()));
    auto from_call = replaceCallsignSuffixWithSSID(callsign, baseCallsign(callsign));

    out().aprsGrid({now_, by_call, from_call, grid, comment});
}

// mainwindow.cpp:4404-4421. ORACLE: Q_EMIT pskReporterAddRemoteStation -> SPOT's nets.
bool Assembler::pskLogReport(const std::string& callsign) const {
    if (!config_.spot_to_reporting_networks || blacklisted(callsign)) return false;
    return true;
}

// guiUpdate (4423-4757): only the once-a-second receive part (4638-4745).
// Not transmitting.
void Assembler::tick(int64_t now_ms) {
    now_ = now_ms;
    int64_t ms = now_ % 86400000;
    int nsec = static_cast<int>(ms / 1000);

    // Once per second:
    if (nsec != m_sec0) {
        m_sec0 = nsec;

        // at the end of the period
        bool forceDirty = false;
        const int TRperiod = config_.tr_period;
        if (m_sec0 % (TRperiod - 2) == 0 || m_sec0 % (TRperiod) == 0 || m_sec0 % (TRperiod + 2) == 0) {
            // force rx dirty at the end of the period
            forceDirty = true;
        }
        if (!forceDirty) {
            forceDirty = !m_rxActivityQueue.empty();
        }

        // once per second...but not when we're transmitting, unless it's in the first second...
        if (!m_transmitting || (m_sec0 % (TRperiod) == 0)) {
            // process all received activity...
            processActivity(forceDirty);

            // ORACLE: processTxQueue() (transmit) left out

            // once processed, lets update the display...
            displayActivity(forceDirty);
            // ORACLE: updateButtonDisplay(), updateTextDisplay() (GUI) left out
            printTextChanges();  // ORACLE: output
        }
    }
}

// mainwindow.cpp:8157-8181.
void Assembler::processActivity(bool force) {
    if (!m_rxDirty && !force) {
        return;
    }

    // Recent Rx Activity
    processRxActivity();

    // Process Idle Activity
    processIdleActivity();

    // Grouped Compound Activity
    processCompoundActivity();

    // Buffered Activity
    processBufferedActivity();

    // Command Activity
    processCommandActivity();

    // Process PSKReporter Spots
    processSpots();

    m_rxDirty = false;
}

// mainwindow.cpp:8192-8226. The loop's `auto [offset, activity]` binds the
// map's value by reference (asKeyValueRange yields pairs of references), so
// the marker is appended to the band activity itself.
void Assembler::processIdleActivity() {
    auto const now = now_;

    // if we detect an idle offset, insert an ellipsis into the activity queue and band activity

    for (auto& [offset, activity] : m_bandActivity) {
        if (activity.empty()) continue;

        auto const last = activity.back();

        if ((last.bits & varicode::JS8CallLast) == varicode::JS8CallLast) continue;
        if (last.text == asmtext::MFI) continue;
        if (secsTo(last.utcTimestamp, now) < submode::period(last.submode) * 1.50) continue;

        ActivityDetail d = {};
        d.text = asmtext::MFI;
        d.utcTimestamp = last.utcTimestamp;
        d.snr = last.snr;
        d.tdrift = last.tdrift;
        d.dial = last.dial;
        d.offset = last.offset;
        d.submode = last.submode;

        bool const buffered = hasExistingMessageBuffer(d.submode, offset, false, nullptr);  // ORACLE: output (same call)
        if (buffered) {
            m_messageBuffer[offset].msgs.push_back(d);
        }
        out().idle({now_, offset, d.utcTimestamp, buffered});  // ORACLE: output

        m_rxActivityQueue.push_back(d);
        activity.push_back(d);
    }
}

// mainwindow.cpp:8228-8375.
void Assembler::processRxActivity() {
    if (m_rxActivityQueue.empty()) {
        return;
    }

    int freqOffset = freq();

    while (!m_rxActivityQueue.empty()) {
        ActivityDetail d = m_rxActivityQueue.front();
        m_rxActivityQueue.pop_front();
        ActivityDetail const api = d;  // ORACLE: sendNetworkMessage("RX.ACTIVITY", d.text, {...}) -> RXACT

        // use the actual frequency and check its delta from our current frequency
        // meaning, if our current offset is 1502 and the d.freq is 1492, the delta is <= 10;
        bool shouldDisplay = std::abs(d.offset - freqOffset) <= submode::rxThreshold(d.submode);

        int prevOffset = d.offset;
        if (hasExistingMessageBuffer(d.submode, d.offset, false, &prevOffset) &&
            ((m_messageBuffer[prevOffset].cmd.to == my_callsign()) ||
             // (isAllCallIncluded(m_messageBuffer[prevOffset].cmd.to))     || // uncomment this if we want to incrementally print allcalls
             (isGroupCallIncluded(m_messageBuffer[prevOffset].cmd.to)))) {
            d.isBuffered = true;
            shouldDisplay = true;

            if (!m_messageBuffer[prevOffset].compound.empty()) {
                auto lastCompound = m_messageBuffer[prevOffset].compound.back();

                // fixup compound call incremental text
                d.text = arg(arg(std::string("%1: %2"), lastCompound.call), d.text);
                d.utcTimestamp = qMin(d.utcTimestamp, lastCompound.utcTimestamp);
            }

        } else if (false /* hasClosedExistingMessageBuffer(d.offset): the active #else branch returns false */) {
            // incremental typeahead should just be displayed...
            // TODO: should the buffer be reopened?
            shouldDisplay = true;

        } else if (d.isDirected && qstr::contains(d.text, "<....>")) {
            // if this is a _partial_ directed message, skip until the complete call comes through.
            out().rxActivity({now_, api, d.isBuffered, RxActivity::SkipPartial});  // ORACLE: output
            continue;

        } else if (d.isDirected && (qstr::contains(d.text, ": HB ") || qstr::contains(d.text, ": @ALLCALL HB"))) {  // TODO: HEARTBEAT
            // if this is a heartbeat, process elsewhere...
            out().rxActivity({now_, api, d.isBuffered, RxActivity::SkipHb});  // ORACLE: output
            continue;
        }

        out().rxActivity({now_, api, d.isBuffered, shouldDisplay ? RxActivity::Show : RxActivity::Hide});  // ORACLE: output

        // if this is the first data frame of a standard message, parse the first word callsigns and spot them :)
        if ((d.bits & varicode::JS8CallFirst) == varicode::JS8CallFirst && !d.isDirected && !d.isCompound) {
            auto calls = varicode::parseCallsigns(d.text);
            if (!calls.empty()) {
                auto theirCall = calls.front();
                if (qstr::starts_with(d.text, theirCall) &&
                    qstr::mid(d.text, static_cast<long long>(theirCall.size()), 1) == ":") {
                    CallDetail cd = {};
                    cd.call = theirCall;
                    cd.dial = d.dial;
                    cd.offset = d.offset;
                    cd.snr = d.snr;
                    cd.bits = d.bits;
                    cd.tdrift = d.tdrift;
                    cd.utcTimestamp = d.utcTimestamp;
                    cd.submode = d.submode;
                    logCallActivity(cd, true);
                }
            }
        }

        // TODO: incremental printing of directed messages
        // Display if:
        // 1) this is a directed message header "to" us and should be buffered...
        // 2) or, this is a buffered message frame for a buffer with us as the recipient.

        if (!shouldDisplay) {
            continue;
        }

        bool isFirst = (d.bits & varicode::JS8CallFirst) == varicode::JS8CallFirst;
        bool isLast = (d.bits & varicode::JS8CallLast) == varicode::JS8CallLast;

        // if we're the last message, let's display our EOT character
        if (isLast) {
            d.text = arg(arg(std::string("%1 %2 "), varicode::rstrip(d.text)), std::string(1, asmtext::EOT));
        }

        // log it to the display!
        displayTextForFreq(d.text, d.offset, d.utcTimestamp, false, isFirst, isLast);

        // if we've received a message to be displayed, we should bump the repeat buttons...
        // ORACLE: resetAutomaticIntervalTransmissions(true, false); (transmit)

        if (isLast) {
            clearOffsetDirected(d.offset);
        }

        if (isLast && !d.isBuffered) {
            // buffered commands need the rxFrameBlockNumbers cache so it can fixup its display
            // all other "last" data frames can clear the rxFrameBlockNumbers cache so the next message will be on a new line.
            m_rxFrameBlockNumbers.erase(d.offset);
        }
    }
}

// mainwindow.cpp:8377-8467.
void Assembler::processCompoundActivity() {
    if (m_messageBuffer.empty()) {
        return;
    }

    // group compound callsign and directed commands together.
    std::vector<int> keys;
    for (auto const& kv : m_messageBuffer) keys.push_back(kv.first);
    for (int freq : keys) {
        auto& buffer = m_messageBuffer[freq];

        if (buffer.compound.empty()) {
            continue;
        }

        // if we don't have an initialized command, skip...
        int bits = buffer.cmd.bits;
        bool validBits = (bits == varicode::JS8Call ||
                          ((bits & varicode::JS8CallFirst) == varicode::JS8CallFirst) ||
                          ((bits & varicode::JS8CallLast) == varicode::JS8CallLast) ||
                          ((bits & varicode::JS8CallData) == varicode::JS8CallData));
        if (!validBits) {
            continue;
        }

        // if we need two compound calls, but less than two have arrived...skip
        if (buffer.cmd.from == "<....>" && buffer.cmd.to == "<....>" && buffer.compound.size() < 2) {
            continue;
        }

        // if we need one compound call, but non have arrived...skip
        if ((buffer.cmd.from == "<....>" || buffer.cmd.to == "<....>") && buffer.compound.size() < 1) {
            continue;
        }

        if (buffer.cmd.from == "<....>") {
            auto d = buffer.compound.front();
            buffer.compound.pop_front();
            buffer.cmd.from = d.call;
            buffer.cmd.grid = d.grid;
            buffer.cmd.isCompound = true;
            buffer.cmd.utcTimestamp = qMin(buffer.cmd.utcTimestamp, d.utcTimestamp);

            if ((d.bits & varicode::JS8CallLast) == varicode::JS8CallLast) {
                buffer.cmd.bits = d.bits;
            }
            Buffer b(now_, Buffer::ResolveFrom);
            b.offset = freq;
            b.call = d.call;
            out().buffer(b);  // ORACLE: output
        }

        if (buffer.cmd.to == "<....>") {
            auto d = buffer.compound.front();
            buffer.compound.pop_front();
            buffer.cmd.to = d.call;
            buffer.cmd.isCompound = true;
            buffer.cmd.utcTimestamp = qMin(buffer.cmd.utcTimestamp, d.utcTimestamp);

            if ((d.bits & varicode::JS8CallLast) == varicode::JS8CallLast) {
                buffer.cmd.bits = d.bits;
            }
            Buffer b(now_, Buffer::ResolveTo);
            b.offset = freq;
            b.call = d.call;
            out().buffer(b);  // ORACLE: output
        }

        if ((buffer.cmd.bits & varicode::JS8CallLast) != varicode::JS8CallLast) {
            continue;
        }

        // fixup the datetime with the "minimum" dt seen
        // this will allow us to delete the activity lines
        // when the compound buffered command comes in.
        auto dt = buffer.cmd.utcTimestamp;
        for (auto const& c : buffer.compound) {
            dt = qMin(dt, c.utcTimestamp);
        }
        for (auto const& m : buffer.msgs) {
            dt = qMin(dt, m.utcTimestamp);
        }
        buffer.cmd.utcTimestamp = dt;

        Buffer b(now_, Buffer::CloseCompound);
        b.offset = freq;
        b.from = buffer.cmd.from;
        b.to = buffer.cmd.to;
        b.cmd = buffer.cmd.cmd;
        out().buffer(b);  // ORACLE: qDebug

        m_rxCommandQueue.push_back(buffer.cmd);
        m_messageBuffer.erase(freq);

        // TODO: only if to me?
        m_lastClosedMessageBufferOffset = freq;
    }
}

// mainwindow.cpp:8469-8558.
void Assembler::processBufferedActivity() {
    if (m_messageBuffer.empty()) return;

    std::vector<int> keys;
    for (auto const& kv : m_messageBuffer) keys.push_back(kv.first);
    for (int freq : keys) {
        auto buffer = m_messageBuffer[freq];

        // check to make sure we empty old buffers by getting the latest timestamp
        // and checking to see if it's older than one minute.
        auto dt = now_ - 86400000LL;  // currentDateTimeUtc().addDays(-1)
        if (isValid(buffer.cmd.utcTimestamp)) {
            dt = qMax(dt, buffer.cmd.utcTimestamp);
        }
        if (!buffer.compound.empty()) {
            dt = qMax(dt, buffer.compound.back().utcTimestamp);
        }
        if (!buffer.msgs.empty()) {
            dt = qMax(dt, buffer.msgs.back().utcTimestamp);
        }

        // if the buffer has messages older than 1 minute, and we still haven't closed it, let's mark it as the last frame
        if (secsTo(dt, now_) > 60 && !buffer.msgs.empty()) {
            buffer.msgs.back().bits |= varicode::JS8CallLast;
            Buffer b(now_, Buffer::AgeLast);
            b.offset = freq;
            b.latest = dt;
            out().buffer(b);  // ORACLE: output
        }

        // but, if the buffer is older than 1.5 minutes, and we still haven't closed it, just remove it and skip
        if (secsTo(dt, now_) > 90) {
            Buffer b(now_, Buffer::Expire);
            b.offset = freq;
            b.latest = dt;
            b.from = buffer.cmd.from;
            b.to = buffer.cmd.to;
            b.cmd = buffer.cmd.cmd;
            b.compound = static_cast<int>(buffer.compound.size());
            b.msgs = static_cast<int>(buffer.msgs.size());
            out().buffer(b);  // ORACLE: output
            m_messageBuffer.erase(freq);
            continue;
        }

        // if the buffer has no messages, skip
        if (buffer.msgs.empty()) {
            continue;
        }

        // if the buffered message hasn't seen the last message, skip
        if ((buffer.msgs.back().bits & varicode::JS8CallLast) != varicode::JS8CallLast) {
            continue;
        }

        std::string message;
        for (auto const& part : buffer.msgs) {
            message.append(part.text);
        }
        message = varicode::rstrip(message);

        std::string checksum;

        bool valid = false;
        int checksumSizeOut = -1;  // ORACLE: output

        if (varicode::isCommandBuffered(buffer.cmd.cmd)) {
            int checksumSize = varicode::isCommandChecksumed(buffer.cmd.cmd);
            checksumSizeOut = checksumSize;

            if (checksumSize == 32) {
                message = varicode::lstrip(message);
                checksum = qstr::right(message, 6);
                message = qstr::left(message, static_cast<long long>(message.size()) - 7);
                valid = checksum32Valid(checksum, message);
            } else if (checksumSize == 16) {
                message = varicode::lstrip(message);
                checksum = qstr::right(message, 3);
                message = qstr::left(message, static_cast<long long>(message.size()) - 4);
                valid = checksum16Valid(checksum, message);
            } else if (checksumSize == 0) {
                valid = true;
            }
        } else {
            valid = true;
        }

        Buffer b(now_, Buffer::Complete);
        b.offset = freq;
        b.valid = valid;
        b.checksumSize = checksumSizeOut;
        b.checksum = checksum;
        b.from = buffer.cmd.from;
        b.to = buffer.cmd.to;
        b.cmd = buffer.cmd.cmd;
        b.msgs = static_cast<int>(buffer.msgs.size());
        b.message = message;
        out().buffer(b);  // ORACLE: qDebug

        if (valid) {
            buffer.cmd.bits |= varicode::JS8CallLast;
            buffer.cmd.text = message;
            buffer.cmd.isBuffered = true;
            m_rxCommandQueue.push_back(buffer.cmd);
        }

        // regardless of valid or not, remove the "complete" buffered message from the buffer cache
        m_messageBuffer.erase(freq);
        m_lastClosedMessageBufferOffset = freq;
    }
}

// mainwindow.cpp:8560-8793: up to the end of the RX display of commands
// to me / allcall / my groups; then 8795-8825 and the relay branch's
// receive side (8907-9010). ORACLE: the rest (auto replies, forwarding,
// inbox, message storage, TX queue) is left out.
void Assembler::processCommandActivity() {
    if (m_rxCommandQueue.empty()) {
        return;
    }

    while (!m_rxCommandQueue.empty()) {
        auto d = m_rxCommandQueue.front();
        m_rxCommandQueue.pop_front();

        // ORACLE: auto selectedCallsign = callsignSelected(); (unused before 8793)
        bool isAllCall = isAllCallIncluded(d.to);
        bool isGroupCall = isGroupCallIncluded(d.to);

        // if we need a compound callsign but never got one...skip
        if (d.from == "<....>" || d.to == "<....>") {
            out().cmdSkip({now_, true, d});  // ORACLE: output
            continue;
        }

        // we're only processing a subset of queries at this point
        if (!varicode::isCommandAllowed(d.cmd)) {
            out().cmdSkip({now_, false, d});  // ORACLE: output
            continue;
        }

        // is this to me?
        bool toMe = d.to == qstr::trimmed(my_callsign()) || d.to == qstr::trimmed(baseCallsign(my_callsign()));

        // log call activity...
        CallDetail cd = {};
        cd.call = d.from;
        cd.grid = d.grid;
        cd.snr = d.snr;
        cd.dial = d.dial;
        cd.offset = d.offset;
        cd.bits = d.bits;
        cd.ackTimestamp = qstr::contains(d.text, ": ACK") || toMe ? d.utcTimestamp : NO_TIME;
        cd.utcTimestamp = d.utcTimestamp;
        cd.tdrift = d.tdrift;
        cd.submode = d.submode;
        logCallActivity(cd, true);
        logHeardGraph(d.from, d.to);

        // PROCESS BUFFERED HEARING FOR EVERYONE
        if (d.cmd == " HEARING") {
            // 1. parse callsigns
            // 2. log it to the heard graph
            auto calls = varicode::parseCallsigns(d.text);
            for (auto const& call : calls) {
                logHeardGraph(d.from, call);
            }
        }

        // PROCESS BUFFERED GRID FOR EVERYONE
        if (d.cmd == " GRID") {
            // 1. parse grids
            // 2. log it to our call activity
            auto grids = varicode::parseGrids(d.text);
            for (auto const& grid : grids) {
                CallDetail cd = {};
                cd.bits = d.bits;
                cd.call = d.from;
                cd.dial = d.dial;
                cd.offset = d.offset;
                cd.grid = grid;
                cd.snr = d.snr;
                cd.utcTimestamp = d.utcTimestamp;
                cd.tdrift = d.tdrift;
                cd.submode = d.submode;

                // PROCESS GRID SPOTS TO APRSIS FOR EVERYONE
                if (d.to == "@APRSIS") {
                    spotAprsGrid(cd.dial, cd.offset, cd.snr, cd.call, cd.grid);
                }

                logCallActivity(cd, true);
            }
        }

        // PROCESS @JS8NET, @APRSIS, AND OTHER GROUP SPOTS FOR EVERYONE
        if (qstr::starts_with(d.to, "@")) {
            spotCmd(d);
        }

        // PROCESS @APRSIS CMD SPOTS FOR EVERYONE
        if (d.to == "@APRSIS") {
            spotAprsCmd(d);
        }

        // PREPARE CMD TEXT STRING
        StringList textList = {arg(arg(arg(std::string("%1: %2%3"), d.from), d.to), d.cmd)};

        if (!d.extra.empty()) {
            textList.push_back(d.extra);
        }

        if (!d.text.empty()) {
            textList.push_back(d.text);
        }

        std::string text = qstr::join(textList, " ");
        bool isLast = (d.bits & varicode::JS8CallLast) == varicode::JS8CallLast;
        if (isLast) {
            // append the eot character to the text
            text = arg(arg(std::string("%1 %2 "), varicode::rstrip(text)), std::string(1, asmtext::EOT));
        }

        // ORACLE: writeMsgTxt(text, d.snr) and sendNetworkMessage("RX.DIRECTED", text, {...}) -> DIRECTED
        out().directed({now_, d, toMe, isAllCall, isGroupCall, text});

        // we're only responding to allcalls if we are participating in the allcall group
        // but, don't avoid for heartbeats...those are technically allcalls but are processed differently
        if (isAllCall && config_.avoid_allcall && d.cmd != " CQ" && d.cmd != " HB" && d.cmd != " HEARTBEAT") {
            continue;
        }

        // we're only responding to allcall, groupcalls, and our callsign at this point, so we'll end after logging the callsigns we've heard
        if (!isAllCall && !toMe && !isGroupCall) {
            continue;
        }

        ActivityDetail ad = {};
        ad.isLowConfidence = false;
        ad.isDirected = true;
        ad.bits = d.bits;
        ad.dial = d.dial;
        ad.offset = d.offset;
        ad.snr = d.snr;
        ad.text = text;
        ad.utcTimestamp = d.utcTimestamp;

        // we'd be double printing here if were on frequency, so let's be "smart" about this...
        bool shouldDisplay = true;

        // don't display ping allcalls
        if (isAllCall && (d.cmd != " " || qstr::contains(ad.text, "@HB HEARTBEAT"))) {
            shouldDisplay = false;
        }

        if (shouldDisplay) {
            // ACKs and SNRs are the most likely source of items to be overwritten (multiple responses at once)...
            // so don't overwrite those (i.e., print each on a new line)
            bool shouldOverwrite = (!qstr::contains(d.cmd, " ACK") && !qstr::contains(d.cmd, " SNR")); /* && isRecentOffset(d.freq);*/

            if (shouldOverwrite) {
                // ... maybe we could delete the last line that had this message on this frequency...
                rx_.deleteLastLineWith(timeString(d.utcTimestamp));
            }

            // log it to the display!
            displayTextForFreq(ad.text, ad.offset, ad.utcTimestamp, false, true, false);

            // ORACLE: the commented-out RX.DIRECTED.ME block, resetAutomaticIntervalTransmissions and tryNotify("directed") left out
        }

        // mainwindow.cpp:8795-8825.
        // we're only responding to callsigns in our whitelist if we have one defined...
        // make sure the whitelist is empty (no restrictions) or the from callsign or its base callsign is on it
        auto in = [](const std::vector<std::string>& l, const std::string& c) {
            return std::find(l.begin(), l.end(), c) != l.end();
        };
        auto const& whitelist = config_.auto_whitelist;
        if (!whitelist.empty() && !(in(whitelist, d.from) || in(whitelist, baseCallsign(d.from)))) {
            continue;
        }

        // we'll never reply to a blacklisted callsign or base callsign
        auto const& blacklist = config_.auto_blacklist;
        if (!blacklist.empty() && (in(blacklist, d.from) || in(blacklist, baseCallsign(d.from)))) {
            continue;
        }

        // ORACLE: the allcall timeout (m_txAllcallCommandCache, filled only when a reply is queued) and
        // m_tx_watchdog (set only before a transmission and in HB mode) never skip: nothing is transmitted.

        // HACK: if this is an autoreply cmd and relay path is populated and cmd is not MSG or MSG TO:, then swap out the relay path
        if (varicode::isCommandAutoreply(d.cmd) && !d.relayPath.empty() && !qstr::starts_with(d.cmd, " MSG") &&
            !qstr::starts_with(d.cmd, " QUERY")) {
            d.from = d.relayPath;
        }

        // ORACLE: of the reply chain (8828-9390) only the relay branch (8907-9010) changes receive-side
        // state (call activity, the command queue): its receive side is kept, the replies and every
        // other branch (transmit, inbox, message storage) left out. The branches before it test d.cmd
        // against other commands, so ">" always reaches it.
        // PROCESS RELAY
        if (d.cmd == ">" && !isAllCall && !config_.relay_off) {
            // 1. see if there are any more hops to process
            // 2. if so, forward
            // 3. otherwise, display alert & reply dialog

            // if the text starts with a callsign, and relay is not disabled, and this is not a group callsign, then relay.
            if (relayre::callTo(d.text) && !isGroupCall) {
                // ORACLE: the forward reply (transmit side) left out
                out().relay({now_, Relay::Forward, d, {}});  // ORACLE: output

                // otherwise, as long as we're not an ACK...alert the user and either send an ACK or Message
            } else if (!qstr::starts_with(d.text, "ACK")) {
                // parse out the callsign path
                auto calls = parseRelayPathCallsigns(d.from, d.text);

                // put these third party calls in the heard list
                for (auto const& call : calls) {
                    CallDetail cd = {};
                    cd.call = call;
                    cd.snr = -64;
                    cd.dial = d.dial;
                    cd.offset = d.offset;
                    cd.through = d.from;
                    cd.utcTimestamp = now_;
                    cd.tdrift = d.tdrift;
                    cd.submode = d.submode;
                    logCallActivity(cd, false);
                }

                d.relayPath = qstr::join(calls, ">");

                // ORACLE: reply = QString("%1 ACK").arg(d.relayPath); (transmit side) left out

                // check to see if the relay text contains a command that should be replied to instead of an ack.
                StringList relayedCmds = qstr::split(d.text, " ", false);
                if (!relayedCmds.empty()) {
                    auto first = relayedCmds.front();

                    auto valid = varicode::isCommandAllowed(first);
                    if (!valid) {
                        first = " " + first;
                        valid = varicode::isCommandAllowed(first);
                        if (valid) {
                            relayedCmds.erase(relayedCmds.begin());
                        }
                    }

                    // HACK: "MSG TO:" should be supported but contains a space :(
                    if (!relayedCmds.empty()) {
                        if (first == " MSG") {
                            auto second = relayedCmds.front();
                            if (second == "TO:") {
                                first = " MSG TO:";
                                relayedCmds.erase(relayedCmds.begin());
                            } else if (qstr::starts_with(second, "TO:")) {
                                first = " MSG TO:";
                                relayedCmds[0] = qstr::mid(second, 3);
                            }
                        } else if (first == " QUERY") {
                            auto second = relayedCmds.front();
                            if (second == "MSGS" || second == "MSGS?") {
                                first = " QUERY MSGS";
                                relayedCmds.erase(relayedCmds.begin());
                            } else if (second == "CALL") {
                                first = " QUERY CALL";
                                relayedCmds.erase(relayedCmds.begin());
                            }
                        }
                    }

                    if (varicode::isCommandAllowed(first) && varicode::isCommandAutoreply(first)) {
                        CommandDetail rd = {};
                        rd.bits = d.bits;
                        rd.cmd = first;
                        rd.dial = d.dial;
                        rd.offset = d.offset;
                        rd.from = d.from;  // note, MSG and QUERY commands are not set with from as the relay path.
                        rd.relayPath = d.relayPath;
                        rd.text = qstr::join(relayedCmds, " ");  // d.text;
                        rd.to = d.to;
                        rd.utcTimestamp = d.utcTimestamp;

                        out().relay({now_, Relay::Requeue, rd, calls});  // ORACLE: output
                        m_rxCommandQueue.push_front(rd);
                        continue;
                    }
                }

                out().relay({now_, Relay::Ack, d, calls});  // ORACLE: output
                // STORE_RELAY_MSGS_TO_INBOX is not defined (0): no addCommandToMyInbox(d).
            }
        }
        // ORACLE: the reply itself (9363-9390: enqueueMessage etc.) is left out.
    }
}

// mainwindow.cpp:9568-9579: the sender, then each call after *DE* or VIA,
// the last first.
StringList Assembler::parseRelayPathCallsigns(const std::string& from, const std::string& text) {
    StringList calls;
    for (auto const& call : relayre::callDe(text)) {
        calls.insert(calls.begin(), call);
    }
    calls.insert(calls.begin(), from);
    return calls;
}

// mainwindow.cpp:9581-9625.
void Assembler::processSpots() {
    if (!config_.spot_to_reporting_networks) {
        m_rxCallQueue.clear();
        return;
    }

    if (m_rxCallQueue.empty()) {
        return;
    }

    // Is it ok to post spots to PSKReporter?
    int nsec = static_cast<int>(now_ / 1000 - m_secBandChanged);
    bool okToPost = (nsec > (4 * config_.tr_period) / 5);
    if (!okToPost) {
        out().spotHold({now_, static_cast<int>(m_rxCallQueue.size()), nsec});  // ORACLE: output
        return;
    }

    while (!m_rxCallQueue.empty()) {
        CallDetail d = m_rxCallQueue.front();
        m_rxCallQueue.pop_front();
        if (d.call.empty()) {
            continue;
        }

        if (blacklisted(d.call)) {
            continue;
        }

        bool const sc = spotReport(d.call);
        bool const pr = pskLogReport(d.call);

        // ORACLE: the two network enqueues and sendNetworkMessage("RX.SPOT", ...) -> SPOT
        out().spot({now_, d, sc, pr});
    }
}

// mainwindow.cpp:9692-9705 (displayCallActivity: GUI only, left out).
void Assembler::displayActivity(bool force) {
    if (!m_rxDisplayDirty && !force) {
        return;
    }

    // Band Activity
    displayBandActivity();

    // Call Activity
    // ORACLE: displayCallActivity(); (table only)

    m_rxDisplayDirty = false;
}

// mainwindow.cpp:9707-10055 without the QTableWidget: the rows it would
// show, a Band call for each that changed (age aside).
void Assembler::displayBandActivity() {
    auto now = now_;

    // Selected Offset
    int selectedOffset = -1;  // ORACLE: no row selected

    std::map<int, BandRow> rows;  // ORACLE: output

    {
        // Sort!
        // ORACLE: by offset (std::map order).
        for (auto& [offset, itemsRef] : m_bandActivity) {
            bool isOffsetSelected = (offset == selectedOffset);

            std::vector<ActivityDetail> items = itemsRef;
            if (items.size() > 0) {
                int64_t timestamp = NO_TIME;
                StringList text;
                std::string age;
                int snr = 0;
                float tdrift = 0;
                int submode = -1;

                int activityAging = config_.activity_aging;

                // hide items that shouldn't appear

                for (size_t i = 0; i < items.size(); i++) {
                    auto item = items[i];

                    bool shouldDisplay = true;

                    // hide aged items
                    if (!isOffsetSelected && activityAging && secsTo(item.utcTimestamp, now) / 60 >= activityAging) {
                        shouldDisplay = false;
                    }

                    // hide heartbeat items
                    if (!config_.show_band_heartbeats) {
                        // hide heartbeats and acks if we have heartbeating hidden
                        if (qstr::contains(item.text, " @HB ") || qstr::contains(item.text, " HEARTBEAT ")) {
                            shouldDisplay = false;

                            // hide the previous item if this it shouldn't be displayed either...
                            if (i > 0 && items[i - 1].shouldDisplay && qstr::ends_with(items[i - 1].text, ": ")) {
                                items[i - 1].shouldDisplay = false;
                            }
                        }

                        // if our previous item should not be displayed (or this is the first frame) and we have a MSG ID, then don't display it either.
                        if ((i == 0 || (i > 0 && !items[i - 1].shouldDisplay)) && (qstr::contains(item.text, " MSG ID "))) {
                            shouldDisplay = false;
                        }
                    }

                    // hide empty items
                    if (item.text.empty()) {
                        shouldDisplay = false;
                    }

                    // set the visibility of the item
                    items[i].shouldDisplay = shouldDisplay;
                }

                // show the items that should appear
                for (ActivityDetail item : items) {
                    if (!item.shouldDisplay) {
                        continue;
                    }

                    if (item.isLowConfidence) {
                        item.text = arg(std::string("[%1]"), item.text);
                    }

                    if ((item.bits & varicode::JS8CallLast) == varicode::JS8CallLast) {
                        // append the eot character to the text
                        item.text = arg(arg(std::string("%1 %2 "), varicode::rstrip(item.text)), std::string(1, asmtext::EOT));
                    }
                    text.push_back(item.text);
                    snr = item.snr;
                    age = since(item.utcTimestamp, now);
                    timestamp = item.utcTimestamp;
                    tdrift = item.tdrift;
                    submode = item.submode;
                }

                auto joined = varicode::rstrip(qstr::join(text, ""));
                if (joined.empty()) {
                    continue;
                }

                auto snrText = varicode::formatSNR(snr);
                std::string name = submode::name(submode);

                bool isDirectedAllCall = false;
                bool const highlightMyCall =
                    (isDirectedOffset(offset, &isDirectedAllCall) && !isDirectedAllCall) || isMyCallIncluded(text.back());

                bool highlightCQ = false;
                if (!text.empty()) {
                    // joined.split(QRegularExpression("[:> ]"), Qt::SkipEmptyParts)
                    std::set<std::string> words;
                    std::string w;
                    for (char ch : joined + " ") {
                        if (ch == ':' || ch == '>' || ch == ' ') {
                            if (!w.empty()) words.insert(w);
                            w.clear();
                        } else {
                            w += ch;
                        }
                    }

                    if (words.count("CQ")) {
                        highlightCQ = true;
                    }
                    // ORACLE: primary/secondary highlight words: none by default
                }

                // ORACLE: the row's cells: "%1 Hz" offset, age, "%1 dB" SNR (empty if
                // formatSNR is), "%1 ms" tdrift, submode letter, joined text.
                std::string sub = qstr::left(name, 1);
                std::replace(sub.begin(), sub.end(), 'H', 'N');
                BandRow r;
                r.offset = offset;
                r.age = age;
                r.snr = snrText.empty() ? std::string("") : arg(std::string("%1 dB"), snrText);
                r.tdrift = arg(std::string("%1 ms"), static_cast<int>(1000 * tdrift));
                r.sub = sub;
                r.last = timestamp;
                r.mycall = highlightMyCall;
                r.cq = highlightCQ;
                r.text = joined;
                rows[offset] = r;
            }
        }
    }

    // ORACLE: output the rows that changed (ignoring age) and the rows gone.
    auto same = [](const BandRow& a, const BandRow& b) {
        return a.snr == b.snr && a.tdrift == b.tdrift && a.sub == b.sub && a.last == b.last && a.mycall == b.mycall &&
               a.cq == b.cq && a.text == b.text;
    };
    for (auto const& [offset, r] : rows) {
        auto const it = m_bandRows.find(offset);
        if (it == m_bandRows.end() || !same(it->second, r)) out().band({now_, r});
    }
    for (auto const& [offset, r] : m_bandRows) {
        if (!rows.count(offset)) out().bandGone({now_, offset});
    }
    m_bandRows = std::move(rows);
}

// mainwindow.cpp:8109-8155.
bool Assembler::isDirectedOffset(int offset, bool* pIsAllCall) {
    auto it = m_rxDirectedCache.find(offset / 10 * 10);
    bool isDirected = (it != m_rxDirectedCache.end() && secsTo(it->second.date, now_) < 120);

    if (isDirected && pIsAllCall) {
        *pIsAllCall = it->second.isAllcall;
    }

    return isDirected;
}

void Assembler::clearOffsetDirected(int offset) {
    m_rxDirectedCache.erase(offset / 10 * 10);
    m_rxDirectedCache.erase(offset / 10 * 10 + 10);
}

bool Assembler::isMyCallIncluded(const std::string& text) const {
    std::string myCall = baseCallsign(my_callsign());

    if (myCall.empty()) {
        return false;
    }

    if (!qstr::contains(text, myCall)) {
        return false;
    }

    auto calls = varicode::parseCallsigns(text);
    return std::find(calls.begin(), calls.end(), myCall) != calls.end() ||
           std::find(calls.begin(), calls.end(), my_callsign()) != calls.end();
}

bool Assembler::isAllCallIncluded(const std::string& text) {
    return qstr::contains(text, "@ALLCALL") || qstr::contains(text, "@HB");
}

// mainwindow.cpp:5028-5064.
void Assembler::displayTextForFreq(const std::string& text, int freq, int64_t date, bool isTx, bool isNewLine,
                                   bool isLast) {
    (void)isTx;
    int lowFreq = freq / 10 * 10;
    int highFreq = lowFreq + 10;

    int block = -1;

    if (m_rxFrameBlockNumbers.count(freq)) {
        block = m_rxFrameBlockNumbers[freq];
    } else if (m_rxFrameBlockNumbers.count(lowFreq)) {
        block = m_rxFrameBlockNumbers[lowFreq];
        freq = lowFreq;
    } else if (m_rxFrameBlockNumbers.count(highFreq)) {
        block = m_rxFrameBlockNumbers[highFreq];
        freq = highFreq;
    }

    if (isNewLine) {
        m_rxFrameBlockNumbers.erase(freq);
        m_rxFrameBlockNumbers.erase(lowFreq);
        m_rxFrameBlockNumbers.erase(highFreq);
        block = -1;
    }

    block = rx_.writeMessageTextToUI(timeString(date), text, freq, block, std::string(1, asmtext::EOT));

    // never cache tx or last lines
    if (/*isTx || */ isLast) {
        // reset the cache so we're always progressing forward
        m_rxFrameBlockNumbers.clear();
    } else {
        m_rxFrameBlockNumbers[freq] = block;
        m_rxFrameBlockNumbers[lowFreq] = block;
        m_rxFrameBlockNumbers[highFreq] = block;
    }
}

// ORACLE: the RX window blocks that differ from the last snapshot.
void Assembler::printTextChanges() {
    auto const& blocks = rx_.blocks();
    for (size_t i = 0; i < blocks.size(); ++i) {
        if (i >= m_textBlocks.size() || m_textBlocks[i] != blocks[i]) out().text({now_, static_cast<int>(i), blocks[i]});
    }
    if (blocks.size() < m_textBlocks.size()) out().textCut({now_, static_cast<int>(blocks.size())});
    m_textBlocks = blocks;
}

}  // namespace skimmer::js8
