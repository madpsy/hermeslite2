// JS8Call's text layer, receive side: what a decoded 12-character frame
// says: js8call 2.3's varicode.cpp (Varicode), jsc.cpp
// (JSC::decompress), decodedtext.cpp (DecodedText) and Radio::base_callsign,
// with Qt replaced by std::string of Latin-1 bytes (js8_qstr.h): QString
// indices are byte indices, so the reference's lengths, mid/left/right and
// checksum splits carry over; qstr::to_utf8() converts for output.
//
// A frame is 12 characters of the decoder's 64-character alphabet carrying
// 72 bits, and the decoder's 3 frame bits (First 1, Last 2, Data 4) say
// how to read it. With the Data bit set it is "fast data" (Fast, Turbo and
// Slow submodes): 72 bits of JSC dense-coded text. Otherwise the first 3
// bits are the frame type: 000 heartbeat (a callsign of up to 11
// characters, a grid, CQ/HB flags), 001 compound (a callsign and a grid),
// 010 compound directed (a callsign and a command), 011 directed (from, to,
// command and a number), 1xx data (Normal's text: Huffman or JSC coded).
// DecodedText tries those readings in the reference's order and keeps the
// first that works; its message() is what JS8Call shows in the band
// activity, its directedMessage() the parts the message assembler routes.
//
// Kept exactly, quirks included (each is the reference's behaviour):
// huffDecode keeps scanning the code table after a match (no break);
// QMap::key() returns the first key in key order (" " for 31, " SNR?" for
// 0, " QUERY MSGS" for 12); isCommandBuffered() is true for every known
// command containing a space; Qt mid() with a negative length takes the
// rest; JSC::decompress reads base[k] past its 8 entries for 8 or more
// leading high nibbles (undefined in the reference: see jsc_decompress());
// a callsign value's first character can be any of 38 alphanumerics.
// Regular expressions (grid, base and compound callsign patterns) are
// hand-written matchers with PCRE's leftmost, ordered-alternative, greedy
// backtracking and ASCII \b, tested against QRegularExpression.
// Left out: the transmit side (pack*, buildMessageFrames, JSC::compress,
// huffEncode, escape/unescape) except the checksum makers, which the tests
// use. Checksums hash UTF-8 bytes (QString::toLocal8Bit on Linux).
//
// Contains JS8Call code (GPLv3; varicode.cpp and jsc.cpp
// (C) 2018 Jordan Sherer <kn4crd@gmail.com>).
#pragma once

#include <cstdint>
#include <map>
#include <utility>
#include <string>
#include <vector>

#include "js8_qstr.h"

namespace skimmer::js8 {

using StringList = std::vector<std::string>;
using Bits = std::vector<bool>;  // QVector<bool>

namespace varicode {

// Varicode::SubmodeType
enum SubmodeType : int {
    JS8CallNormal = 0,
    JS8CallFast = 1,
    JS8CallTurbo = 2,
    JS8CallSlow = 4,
    JS8CallUltra = 8,
};

// Varicode::TransmissionType: the decoder's 3 frame bits (Decoded::type).
enum TransmissionType : int {
    JS8Call = 0,       // any other frame of a message
    JS8CallFirst = 1,  // the first frame of a message
    JS8CallLast = 2,   // the last frame of a message
    JS8CallData = 4,   // a fast-data frame (no frame type header)
};

// Varicode::FrameType
enum FrameType : uint8_t {
    FrameUnknown = 255,
    FrameHeartbeat = 0,
    FrameCompound = 1,
    FrameCompoundDirected = 2,
    FrameDirected = 3,
    FrameData = 4,
    FrameDataCompressed = 6,
};
constexpr uint8_t FrameTypeMax = 6;

std::string frameTypeString(uint8_t type);

// The reference's tables (varicode.cpp), QMap order = std::map order.
const std::map<std::string, int>& directedCmds();        // directed_cmds
const std::map<std::string, uint32_t>& basecalls();      // basecalls (groups and "<....>")
const std::map<std::string, std::string>& huffTable();   // hufftable (defaultHuffTable())
constexpr uint32_t nbasecall = 37u * 36 * 10 * 27 * 27 * 27;
constexpr uint16_t nbasegrid = 180 * 180;
constexpr uint16_t nusergrid = nbasegrid + 10;
constexpr uint16_t nmaxgrid = (1 << 15) - 1;
extern const char* const alphabet;    // 41 characters, base-41 checksums
extern const char* const alphabet72;  // the frame alphabet (the first 64 are used)
extern const char* const alphanumeric;

// QMap::key(value): the first key in key order with that value, or "".
std::string directedCmdKey(int value);

std::string rstrip(const std::string& str);
std::string lstrip(const std::string& str);

std::string cqString(int number);
std::string hbString(int number);
bool startsWithCQ(const std::string& text);
bool startsWithHB(const std::string& text);
std::string formatSNR(int snr);

std::string checksum16(const std::string& input);
bool checksum16Valid(const std::string& checksum, const std::string& input);
std::string checksum32(const std::string& input);
bool checksum32Valid(const std::string& checksum, const std::string& input);
// CRCpp's CRC_16_KERMIT and CRC_32_BZIP2 over raw bytes.
uint16_t crc16Kermit(const std::string& bytes);
uint32_t crc32Bzip2(const std::string& bytes);

StringList parseCallsigns(const std::string& input);
StringList parseGrids(const std::string& input);

std::string huffDecode(const std::map<std::string, std::string>& huff, const Bits& bitvec);

Bits strToBits(const std::string& bitvec);
std::string bitsToStr(const Bits& bitvec);
Bits intToBits(uint64_t value, int expected = 0);
uint64_t bitsToInt(const Bits& value);

uint8_t unpack5bits(const std::string& value);
std::string pack5bits(uint8_t packed);
uint8_t unpack6bits(const std::string& value);
std::string pack6bits(uint8_t packed);
uint16_t unpack16bits(const std::string& value);
std::string pack16bits(uint16_t packed);
uint32_t unpack32bits(const std::string& value);
std::string pack32bits(uint32_t packed);
uint64_t unpack64bits(const std::string& value);
std::string pack64bits(uint64_t packed);
uint64_t unpack72bits(const std::string& text, uint8_t* pRem);
std::string pack72bits(uint64_t value, uint8_t rem);

std::string unpackAlphaNumeric22(uint32_t packed, bool* isFlag);
std::string unpackAlphaNumeric50(uint64_t packed);
std::string unpackCallsign(uint32_t value, bool portable);
std::string deg2grid(float dlong, float dlat);
std::string unpackGrid(uint16_t value);
uint8_t unpackCmd(uint8_t value, uint8_t* pNum);

bool isSNRCommand(const std::string& cmd);
bool isCommandAllowed(const std::string& cmd);
bool isCommandBuffered(const std::string& cmd);
int isCommandChecksumed(const std::string& cmd);
bool isCommandAutoreply(const std::string& cmd);
bool isValidCallsign(const std::string& callsign, bool* pIsCompound);
bool isCompoundCallsign(const std::string& callsign);
bool isGroupAllowed(const std::string& group);

StringList unpackHeartbeatMessage(const std::string& text, uint8_t* pType, bool* isAlt, uint8_t* pBits3);
StringList unpackCompoundMessage(const std::string& text, uint8_t* pType, uint8_t* pBits3);
StringList unpackCompoundFrame(const std::string& text, uint8_t* pType, uint16_t* pNum, uint8_t* pBits3);
StringList unpackDirectedMessage(const std::string& text, uint8_t* pType);
std::string unpackDataMessage(const std::string& text);
std::string unpackFastDataMessage(const std::string& text);

}  // namespace varicode

namespace jsc {
constexpr uint32_t size = 262144;
// JSC::map[j].str (js8_jsc_data.cpp), Latin-1.
const char* word(uint32_t j);
// JSC::decompress: (s=7, c=9)-dense coded 4-bit bytes to text.
std::string decompress(const Bits& bits);
}  // namespace jsc

// Radio::base_callsign: the longer side of the first '/', upper-cased.
std::string baseCallsign(std::string callsign);

// decodedtext.h. Frame and texts are Latin-1 (qstr::to_utf8 for output).
class DecodedText {
public:
    // The reference's quality threshold: below it a decode is "low
    // confidence" (shown in [] by JS8Call).
    static constexpr float QUALITY_THRESHOLD = 0.17f;

    // From the decoder's Decoded event (any struct with JS8::Event::Decoded's
    // members: utc, snr, xdt, frequency, data, type, quality, mode), as
    // DecodedText(JS8::Event::Decoded const&): frequency truncated to int,
    // snr through float to int.
    template <class Decoded, class = decltype(std::declval<const Decoded&>().quality)>
    explicit DecodedText(const Decoded& d)
        : DecodedText(std::string(d.data), d.type, d.mode, d.quality < QUALITY_THRESHOLD, d.utc,
                      static_cast<int>(d.frequency), static_cast<float>(d.snr), d.xdt) {}
    // DecodedText(frame, bits, submode): unpack only (time, offset, snr, dt 0).
    DecodedText(const std::string& frame, int bits, int submode);
    // The core constructor (private in the reference).
    DecodedText(const std::string& frame, int bits, int submode, bool isLowConfidence, int time,
                int frequencyOffset, float snr, float dt);

    int bits() const { return bits_; }
    std::string compoundCall() const { return compound_; }
    StringList directedMessage() const { return directed_; }
    float dt() const { return dt_; }
    std::string extra() const { return extra_; }
    std::string frame() const { return frame_; }
    uint8_t frameType() const { return frameType_; }
    int frequencyOffset() const { return frequencyOffset_; }
    bool isAlt() const { return isAlt_; }
    bool isCompound() const { return !compound_.empty(); }
    bool isDirectedMessage() const { return directed_.size() > 2; }
    bool isHeartbeat() const { return isHeartbeat_; }
    bool isLowConfidence() const { return isLowConfidence_; }
    std::string message() const { return message_; }
    int snr() const { return snr_; }
    int submode() const { return submode_; }
    // HHMMSS as an integer (code_time()).
    int time() const { return time_; }

    // [message] + message split on ' ' without empty parts.
    StringList messageWords() const;
    // The ALL.TXT line body ("HH:MM:SS%3d %4.1f %4d S  FRAME         BITS   ").
    std::string string() const;

private:
    bool tryUnpackFastData(const std::string& m);
    bool tryUnpackData(const std::string& m);
    bool tryUnpackHeartbeat(const std::string& m);
    bool tryUnpackCompound(const std::string& m);
    bool tryUnpackDirected(const std::string& m);

    uint8_t frameType_;
    std::string frame_;
    bool isAlt_;
    bool isHeartbeat_;
    bool isLowConfidence_;
    std::string compound_;
    StringList directed_;
    std::string extra_;
    std::string message_;
    int bits_;
    int submode_;
    int time_;
    int frequencyOffset_;
    int snr_;
    float dt_;
};

// The oracle's (js8ref-text, js8ref-decode) DT fields of a DecodedText:
// "\tmessage=\"...\"\tframe=..." with every accessor, strings as UTF-8 in
// double quotes (\\ \" \t \n \r, other bytes < 0x20 and 0x7f as \xNN),
// lists ["a","b"], booleans 0/1, dt as %.9g. A DT line is "DT" + this.
std::string dtFields(const DecodedText& d);
// The oracle's quoting of one string (Latin-1 in, UTF-8 out).
std::string quoteField(const std::string& latin1);

}  // namespace skimmer::js8
