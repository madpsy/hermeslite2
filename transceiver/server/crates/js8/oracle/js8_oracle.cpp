// JS8Call's own message packing, tones and decoder as the reference for crates/js8: varicode.cpp, decodedtext.cpp,
// jsc*.cpp and JS8.cpp compiled as they are, driven by lines on standard input, one answer line (or a few) for each on
// standard output. Fields are tab-separated; text is UTF-8 with \n, \t and \\ escaped, both ways.
//
//   B <call> <grid> <to> <identify 0/1> <data 0/1> <submode> <text>
//                                    Varicode::buildMessageFrames: B <frames>, then per frame
//                                    F <12 characters> <type bits> <tones, digits (one frame in 16; else -)> <as read: see below>
//   D <12 characters> <type bits>    a frame read (DecodedText): R <frame type> <heartbeat> <alt> <compound call>
//                                    <directed parts, '|' between> <extra> <message>
//   K <text>                         Varicode::checksum16: K <3 characters>
//   C <text>                         a callsign: C <valid> <compound> <packed 28 bits> <portable>
//   A <submode> <file> <lo> <hi>     a period's audio (raw s16le, 12 kHz) decoded, 'nfqso' 1500: A <decodes>, then per
//                                    decode X <snr> <dt> <freq> <12 characters> <type bits> <quality>
//
// Built and run by run.sh in a container on the build host.

#include <cassert>
#include <optional>
#include <variant>

#include "JS8.cpp" // (the decoder is in its unnamed namespace)

#include "JS8Submode.hpp"
#include "decodedtext.h"
#include "varicode.h"

#include <QCoreApplication>
#include <QFile>
#include <iostream>

static QString unescape(QString const & s)
{
    QString out;
    for (int i = 0; i < s.size(); ++i)
    {
        if (s[i] == '\\' && i + 1 < s.size())
        {
            auto const c = s[++i];
            out += c == 'n' ? QChar('\n') : c == 't' ? QChar('\t') : c;
        }
        else out += s[i];
    }
    return out;
}

static std::string escape(QString s)
{
    return s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").toStdString();
}

static void read(QString const & frame, int const bits, int const submode)
{
    DecodedText const d(frame, bits, submode);
    std::cout << int(d.frameType()) << '\t' << d.isHeartbeat() << '\t' << d.isAlt() << '\t'
              << escape(d.compoundCall()) << '\t' << escape(d.directedMessage().join('|')) << '\t'
              << escape(d.extra()) << '\t' << escape(d.message()) << '\n';
}

template <typename Mode>
static void decode(QString const & file, int const lo, int const hi)
{
    static auto mode = std::make_unique<DecodeMode<Mode>>();
    QFile f(file);
    if (!f.open(QIODevice::ReadOnly)) throw std::runtime_error("no " + file.toStdString());
    auto const bytes = f.readAll();
    int  const n     = std::min<int>(bytes.size() / 2, Mode::NMAX);
    std::fill(std::begin(dec_data.d2), std::end(dec_data.d2), 0);
    std::copy_n(reinterpret_cast<std::int16_t const *>(bytes.constData()), n, dec_data.d2);
    dec_data.params.nfa       = lo;
    dec_data.params.nfb       = hi;
    dec_data.params.nfqso     = 1500;
    dec_data.params.syncStats = false;

    std::vector<JS8::Event::Decoded> out;
    (*mode)(dec_data, 0, n, [&](JS8::Event::Variant const & e)
    {
        if (auto const d = std::get_if<JS8::Event::Decoded>(&e)) out.push_back(*d);
    });
    std::cout << "A\t" << out.size() << '\n';
    for (auto const & d : out)
        std::cout << "X\t" << d.snr << '\t' << d.xdt << '\t' << d.frequency << '\t' << d.data << '\t' << d.type << '\t' << d.quality << '\n';
}

int main(int argc, char ** argv)
{
    QCoreApplication app(argc, argv);
    qInstallMessageHandler([](QtMsgType, QMessageLogContext const &, QString const &) {});
    std::string l;
    while (std::getline(std::cin, l))
    {
        if (l.empty()) continue;
        auto const f = QString::fromStdString(l).split('\t');
        auto const k = f[0];
        if (k == "B")
        {
            int  const submode = f[6].toInt();
            auto const frames  = Varicode::buildMessageFrames(f[1], f[2], f[3], unescape(f[7]), f[4] == "1", f[5] == "1", submode);
            std::cout << "B\t" << frames.size() << '\n';
            for (auto const & [frame, bits] : frames)
            {
                std::array<int, 79> tones;
                JS8::encode(bits, JS8::Costas::array(JS8::Submode::costas(submode)), frame.toStdString().c_str(), tones.data());
                std::cout << "F\t" << frame.toStdString() << '\t' << bits << '\t';
                static int n = 0;
                if (n++ % 16) std::cout << '-';
                else for (auto const t : tones) std::cout << t;
                std::cout << '\t';
                read(frame, bits, submode);
            }
        }
        else if (k == "D")
        {
            std::cout << "R\t";
            read(f[1], f[2].toInt(), 0);
        }
        else if (k == "K") std::cout << "K\t" << Varicode::checksum16(unescape(f[1])).toStdString() << '\n';
        else if (k == "C")
        {
            bool       compound = false;
            bool       portable = false;
            bool const valid    = Varicode::isValidCallsign(f[1], &compound);
            auto const packed   = Varicode::packCallsign(f[1], &portable);
            std::cout << "C\t" << valid << '\t' << compound << '\t' << Varicode::isCompoundCallsign(f[1]) << '\t' << packed << '\t' << portable << '\n';
        }
        else if (k == "A")
        {
            int const lo = f[3].toInt();
            int const hi = f[4].toInt();
            switch (f[1].toInt())
            {
                case 0: decode<ModeA>(f[2], lo, hi); break;
                case 1: decode<ModeB>(f[2], lo, hi); break;
                case 2: decode<ModeC>(f[2], lo, hi); break;
                case 4: decode<ModeE>(f[2], lo, hi); break;
                case 8: decode<ModeI>(f[2], lo, hi); break;
            }
        }
        std::cout.flush();
    }
}
