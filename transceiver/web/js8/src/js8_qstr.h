// Qt string semantics for the JS8 code (js8_text, the assembler), on
// std::string holding Latin-1 bytes: one byte per QChar, so the reference's
// QString indices, lengths and mid/left/right carry over unchanged. Every
// string the receive side makes is Latin-1: the decoder's frames are ASCII
// and the JSC word table (js8_jsc_data.cpp) is Latin-1 (QLatin1String in
// jsc.cpp). to_utf8() converts for output (log lines, the web page, the
// oracle's DT lines).
//
// What is reproduced here, as Qt 6.4 does it (differential-tested against
// QString in the test harness):
//   mid(pos, len)   pos > size: empty; len < 0 or past the end: to the end;
//                   negative pos as QContainerImplHelper::mid.
//   left/right(n)   n < 0 or n >= size: the whole string.
//   trimmed(), simplified(), is_space(): QChar::isSpace for U+0000..U+00FF
//                   (0x09-0x0D, 0x20, 0x85, 0xA0).
//   split(sep, skip_empty), join(list, sep), count(), list mid().
//   arg(): QString::arg's escape rules, including the chaining quirk: each
//                   .arg() replaces every occurrence of the LOWEST %n (n from
//                   0 to 99, one or two digits, optional L; Qt 6.4 also
//                   takes the superscripts ¹²³ as digits) in the current
//                   string, including escapes a previous .arg() substituted
//                   in. Integer args with fill '0' pad after the sign (-05);
//                   double args format 'f' round the exact binary value half
//                   away from zero (0.25 -> "0.3") where printf rounds half
//                   to even, and -0.04 gives "-0.0" while -0.0 gives "0.0".
//                   %Ln (the localized form) is formatted as Qt's C and
//                   English locales do it: digits grouped by three with ','
//                   (what Qt prints under LC_ALL=C and en_*); the receive
//                   side never puts an L escape into a template itself.
//   to_upper()      QString::toUpper on Latin-1: a-z, 0xE0-0xFE but 0xF7,
//                   and ß -> "SS". Two characters map outside Latin-1 in Qt
//                   (µ -> U+039C, ÿ -> U+0178) and are left unchanged here:
//                   the reference applies toUpper only to callsigns, which
//                   are ASCII.
//
// Contains JS8Call code (GPLv3).
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <string>
#include <vector>

namespace skimmer::js8::qstr {

using List = std::vector<std::string>;

// QChar::isSpace() for U+0000..U+00FF.
inline bool is_space(unsigned char c) { return (c >= 0x09 && c <= 0x0D) || c == 0x20 || c == 0x85 || c == 0xA0; }

// QtPrivate::QContainerImplHelper::mid: the (position, length) a mid() call
// cuts, or false for an empty result.
inline bool mid_range(long long size, long long& pos, long long& len) {
    if (pos > size) return false;
    if (pos < 0) {
        if (len < 0 || len + pos >= size) {
            pos = 0;
            len = size;
            return size > 0;
        }
        if (len + pos <= 0) return false;
        len += pos;
        pos = 0;
    } else if (static_cast<unsigned long long>(len) > static_cast<unsigned long long>(size - pos)) {
        len = size - pos;
    }
    return len > 0;
}

inline std::string mid(const std::string& s, long long pos, long long len = -1) {
    if (!mid_range(static_cast<long long>(s.size()), pos, len)) return {};
    return s.substr(static_cast<size_t>(pos), static_cast<size_t>(len));
}

template <class T>
std::vector<T> mid(const std::vector<T>& v, long long pos, long long len = -1) {
    if (!mid_range(static_cast<long long>(v.size()), pos, len)) return {};
    return std::vector<T>(v.begin() + pos, v.begin() + pos + len);
}

inline std::string left(const std::string& s, long long n) {
    if (static_cast<unsigned long long>(n) >= s.size()) return s;
    return s.substr(0, static_cast<size_t>(n));
}

inline std::string right(const std::string& s, long long n) {
    if (static_cast<unsigned long long>(n) >= s.size()) return s;
    return s.substr(s.size() - static_cast<size_t>(n));
}

inline bool starts_with(const std::string& s, const std::string& p) { return s.compare(0, p.size(), p) == 0; }

inline bool ends_with(const std::string& s, const std::string& p) {
    return s.size() >= p.size() && s.compare(s.size() - p.size(), p.size(), p) == 0;
}

inline bool contains(const std::string& s, char c) { return s.find(c) != std::string::npos; }
inline bool contains(const std::string& s, const std::string& t) { return s.find(t) != std::string::npos; }

inline long long count(const std::string& s, char c) { return std::count(s.begin(), s.end(), c); }

inline std::string trimmed(const std::string& s) {
    size_t a = 0, b = s.size();
    while (a < b && is_space(static_cast<unsigned char>(s[a]))) ++a;
    while (b > a && is_space(static_cast<unsigned char>(s[b - 1]))) --b;
    return s.substr(a, b - a);
}

// Whitespace runs to one ' ', ends trimmed.
inline std::string simplified(const std::string& s) {
    std::string o;
    bool pending = false;
    for (unsigned char c : s) {
        if (is_space(c)) {
            pending = !o.empty();
            continue;
        }
        if (pending) o += ' ';
        pending = false;
        o += static_cast<char>(c);
    }
    return o;
}

// QString::split(sep, Qt::SkipEmptyParts or KeepEmptyParts); an empty
// separator is not supported (the reference never splits on one).
inline List split(const std::string& s, const std::string& sep, bool skip_empty) {
    List out;
    size_t a = 0;
    for (;;) {
        size_t b = s.find(sep, a);
        std::string part = s.substr(a, b == std::string::npos ? std::string::npos : b - a);
        if (!skip_empty || !part.empty()) out.push_back(std::move(part));
        if (b == std::string::npos) break;
        a = b + sep.size();
    }
    return out;
}
inline List split(const std::string& s, char sep, bool skip_empty) { return split(s, std::string(1, sep), skip_empty); }

inline std::string join(const List& l, const std::string& sep) {
    std::string o;
    for (size_t i = 0; i < l.size(); ++i) {
        if (i) o += sep;
        o += l[i];
    }
    return o;
}

// QStringList::removeAll.
inline void remove_all(List& l, const std::string& v) { l.erase(std::remove(l.begin(), l.end(), v), l.end()); }

// QString::toUpper for Latin-1 (see the header comment).
inline std::string to_upper(const std::string& s) {
    std::string o;
    o.reserve(s.size());
    for (unsigned char c : s) {
        if (c >= 'a' && c <= 'z')
            o += static_cast<char>(c - 32);
        else if (c >= 0xE0 && c <= 0xFE && c != 0xF7)
            o += static_cast<char>(c - 32);
        else if (c == 0xDF)
            o += "SS";
        else
            o += static_cast<char>(c);
    }
    return o;
}

// Latin-1 bytes to UTF-8 (QString::toStdString / toUtf8 / toLocal8Bit,
// which is UTF-8 on Linux under Qt 6).
inline std::string to_utf8(const std::string& latin1) {
    std::string o;
    o.reserve(latin1.size());
    for (unsigned char c : latin1) {
        if (c < 0x80) {
            o += static_cast<char>(c);
        } else {
            o += static_cast<char>(0xC0 | (c >> 6));
            o += static_cast<char>(0x80 | (c & 0x3F));
        }
    }
    return o;
}

// ---------------------------------------------------------------------------
// QString::arg

namespace detail {

// Qt 6.4 reads an escape's digits with QChar::digitValue(), which also
// gives the superscripts their values: ¹ 1, ² 2, ³ 3 (U+00B9, B2, B3).
inline int arg_digit(char c) {
    switch (static_cast<unsigned char>(c)) {
    case 0xB9: return 1;
    case 0xB2: return 2;
    case 0xB3: return 3;
    default: return c >= '0' && c <= '9' ? c - '0' : -1;
    }
}

struct ArgEscapes {
    int min_escape = 1 << 30;
    int occurrences = 0;
    int locale_occurrences = 0;
};

// qstring.cpp findArgEscapes().
inline ArgEscapes find_arg_escapes(const std::string& s) {
    ArgEscapes d;
    size_t c = 0, end = s.size();
    while (c != end) {
        while (c != end && s[c] != '%') ++c;
        if (c == end) break;
        if (++c == end) break;
        bool locale_arg = false;
        if (s[c] == 'L') {
            locale_arg = true;
            if (++c == end) break;
        }
        int escape = arg_digit(s[c]);
        if (escape == -1) continue;
        ++c;
        if (c != end) {
            int next = arg_digit(s[c]);
            if (next != -1) {
                escape = 10 * escape + next;
                ++c;
            }
        }
        if (escape > d.min_escape) continue;
        if (escape < d.min_escape) {
            d.min_escape = escape;
            d.occurrences = 0;
            d.locale_occurrences = 0;
        }
        ++d.occurrences;
        if (locale_arg) ++d.locale_occurrences;
    }
    return d;
}

// qstring.cpp replaceArgEscapes(): positive width pads on the left.
inline std::string replace_arg_escapes(const std::string& s, const ArgEscapes& d, int field_width,
                                       const std::string& arg, const std::string& larg, char fill) {
    const long long abs_width = field_width < 0 ? -static_cast<long long>(field_width) : field_width;
    std::string r;
    int repl = 0;
    size_t c = 0, end = s.size();
    while (c != end) {
        size_t text_start = c;
        while (s[c] != '%') ++c;
        size_t escape_start = c++;
        bool localize = s[c] == 'L';
        if (localize) ++c;
        int escape = arg_digit(s[c]);
        if (escape != -1 && c + 1 != end) {
            int digit = arg_digit(s[c + 1]);
            if (digit != -1) {
                ++c;
                escape = 10 * escape + digit;
            }
        }
        if (escape != d.min_escape) {
            r.append(s, text_start, c - text_start);
        } else {
            ++c;
            r.append(s, text_start, escape_start - text_start);
            const std::string& use = localize ? larg : arg;
            long long pad = abs_width - static_cast<long long>(use.size());
            if (field_width > 0 && pad > 0) r.append(static_cast<size_t>(pad), fill);
            r += use;
            if (field_width < 0 && pad > 0) r.append(static_cast<size_t>(pad), fill);
            if (++repl == d.occurrences) {
                r.append(s, c, std::string::npos);
                c = end;
            }
        }
    }
    return r;
}

// QLocaleData::longLongToString in the C locale, base 10 (the only base the
// receive side uses); zero_padded pads with '0' after the sign to width.
inline std::string int_to_string(long long v, int width, bool zero_padded) {
    std::string digits;
    unsigned long long u = v < 0 ? 0ull - static_cast<unsigned long long>(v) : static_cast<unsigned long long>(v);
    do {
        digits.insert(digits.begin(), static_cast<char>('0' + u % 10));
        u /= 10;
    } while (u);
    std::string sign = v < 0 ? "-" : "";
    if (zero_padded) {
        long long n = width - static_cast<long long>(sign.size() + digits.size());
        if (n > 0) digits.insert(0, static_cast<size_t>(n), '0');
    }
    return sign + digits;
}

// The localized form: the integer digits grouped by three with ','.
inline std::string group_digits(const std::string& num) {
    size_t a = 0;
    while (a < num.size() && (num[a] < '0' || num[a] > '9')) ++a;
    size_t b = a;
    while (b < num.size() && num[b] >= '0' && num[b] <= '9') ++b;
    std::string digits = num.substr(a, b - a), g;
    for (size_t i = 0; i < digits.size(); ++i) {
        if (i && (digits.size() - i) % 3 == 0) g += ',';
        g += digits[i];
    }
    return num.substr(0, a) + g + num.substr(b);
}

// QLocaleData::doubleToString(v, precision, DFDecimal) in the C locale:
// the exact binary value rounded half away from zero (double-conversion's
// fixed mode), '-' only on a negative non-zero value, "nan", "inf".
inline std::string double_to_fixed(double v, int precision, int width, bool zero_padded) {
    if (std::isnan(v)) return "nan";
    bool negative = v < 0;
    std::string body;
    if (std::isinf(v)) {
        body = "inf";
    } else {
        // printf with enough digits is exact in glibc: every binary fraction
        // has a finite decimal expansion (at most 1074 digits).
        static thread_local std::vector<char> buf(1600);
        std::snprintf(buf.data(), buf.size(), "%.1100f", std::fabs(v));
        std::string e = buf.data();
        size_t dot = e.find('.');
        std::string ip = e.substr(0, dot);
        std::string fp = e.substr(dot + 1);
        std::string keep = ip + fp.substr(0, static_cast<size_t>(precision));
        if (fp[static_cast<size_t>(precision)] >= '5') {
            int i = static_cast<int>(keep.size()) - 1;
            for (; i >= 0; --i) {
                if (keep[static_cast<size_t>(i)] == '9') {
                    keep[static_cast<size_t>(i)] = '0';
                } else {
                    ++keep[static_cast<size_t>(i)];
                    break;
                }
            }
            if (i < 0) keep.insert(keep.begin(), '1');
        }
        size_t nint = keep.size() - static_cast<size_t>(precision);
        body = keep.substr(0, nint);
        if (precision > 0) body += "." + keep.substr(nint);
    }
    std::string sign = negative ? "-" : "";
    if (zero_padded && !std::isinf(v)) {
        long long n = width - static_cast<long long>(sign.size() + body.size());
        if (n > 0) body.insert(0, static_cast<size_t>(n), '0');
    }
    return sign + body;
}

}  // namespace detail

// s.arg(a, field_width, fill)
inline std::string arg(const std::string& s, const std::string& a, int field_width = 0, char fill = ' ') {
    detail::ArgEscapes d = detail::find_arg_escapes(s);
    if (d.occurrences == 0) return s;
    return detail::replace_arg_escapes(s, d, field_width, a, a, fill);
}
inline std::string arg(const std::string& s, const char* a, int field_width = 0, char fill = ' ') {
    return arg(s, std::string(a), field_width, fill);
}
// s.arg(QChar(c))
inline std::string arg(const std::string& s, char c, int field_width = 0, char fill = ' ') {
    return arg(s, std::string(1, c), field_width, fill);
}

// s.arg(int, field_width, 10, fill)
inline std::string arg(const std::string& s, long long a, int field_width = 0, char fill = ' ') {
    detail::ArgEscapes d = detail::find_arg_escapes(s);
    if (d.occurrences == 0) return s;
    std::string text = detail::int_to_string(a, field_width, fill == '0');
    std::string ltext = detail::group_digits(detail::int_to_string(a, 0, false));
    if (fill == '0') {
        long long n = field_width - static_cast<long long>(ltext.size());
        if (n > 0) ltext.insert(a < 0 ? 1 : 0, static_cast<size_t>(n), '0');
    }
    return detail::replace_arg_escapes(s, d, field_width, text, ltext, fill);
}
inline std::string arg(const std::string& s, int a, int field_width = 0, char fill = ' ') {
    return arg(s, static_cast<long long>(a), field_width, fill);
}
inline std::string arg(const std::string& s, unsigned a, int field_width = 0, char fill = ' ') {
    return arg(s, static_cast<long long>(a), field_width, fill);
}

// s.arg(double, field_width, 'f', precision, fill)
inline std::string arg_f(const std::string& s, double a, int field_width, int precision, char fill = ' ') {
    detail::ArgEscapes d = detail::find_arg_escapes(s);
    if (d.occurrences == 0) return s;
    std::string text = detail::double_to_fixed(a, precision, field_width, fill == '0');
    std::string ltext = detail::group_digits(detail::double_to_fixed(a, precision, 0, false));
    if (fill == '0' && !std::isinf(a) && !std::isnan(a)) {
        long long n = field_width - static_cast<long long>(ltext.size());
        if (n > 0) ltext.insert(a < 0 ? 1 : 0, static_cast<size_t>(n), '0');
    }
    return detail::replace_arg_escapes(s, d, field_width, text, ltext, fill);
}

}  // namespace skimmer::js8::qstr
