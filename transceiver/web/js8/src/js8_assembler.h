// JS8 (JS8Call 2.3.x) message assembly, receive side: what JS8Call makes of
// the frames its decoder hands it: MainWindow's receive path
// (mainwindow.cpp, spec section 5), from the oracle's copy of it
// (js8ref-assemble's assemble.cpp, every line of which is the reference's
// but for what it marks), with Qt and the GUI taken out:
//   processDecodeEvent's Decoded branch: the dedupe, the band activity (an
//     offset's last 10 frames, moved with a drifting station), the message
//     buffers (a buffered command's header and its data frames, a compound
//     call's frames), heartbeats and CQs turned into commands, directed
//     frames queued as commands;
//   guiUpdate's once-a-second work (processActivity, displayActivity):
//     processRxActivity (RX.ACTIVITY, the RX window's text for the selected
//     offset and for buffers to my call or my groups, first-frame callsigns
//     spotted), processIdleActivity (the "……" marker after 1.5 periods of
//     silence in an unfinished transmission), processCompoundActivity
//     (<....> placeholders filled from compound frames), processBuffered-
//     Activity (a buffer assembled once its Last frame is in, checksums
//     checked; Last forced after 60 s, the buffer dropped after 90 s),
//     processCommandActivity up to the RX window (RX.DIRECTED, call
//     activity, the heard graph, GRID/HEARING/@APRSIS/group spots, commands
//     to me/@ALLCALL/my groups shown) and the receive side of its relay
//     branch (a relay to me or my groups: the relay path's calls logged at
//     SNR -64, a relayed autoreply command queued again), processSpots (PSK Reporter, the spot
//     client, RX.SPOT; held for 12 s after the dial changes), and
//     displayBandActivity's rows (aged out after activity_aging minutes,
//     heartbeats hidden if asked, low confidence in [], EOT on Last frames);
//   the RX window (displayTextForFreq, writeMessageTextToUI) on a model of
//     the QTextEdit it writes to (RxWindow below).
// Left out, as the oracle leaves them out: transmitting (the TX queue, auto
// replies, forwarding relays, the inbox and message storage), notifications, ALL.TXT and
// DIRECTED.TXT, the tables' widgets, clearing or caching the activity on a
// band change, auto sync. The settings are Configuration.cpp's defaults
// unless set (AssemblerConfig), the GUI state fixed: not transmitting,
// Normal selected, band activity sorted by offset, no row selected.
//
// Kept exactly, quirks included (each is the reference's behaviour): a lone
// compound frame opens a buffer whose cmd.to is "", so with no callsign set
// its frames are "to me"; a buffer aged out by the 60 s rule ends with the
// idle marker, which a checksummed command then reads its checksum from (and
// fails) and a plain one delivers; a CQ's RX.DIRECTED text repeats the
// frame's; call activity from commands never carries a CQ time; the
// directed display of a command to me deletes the last RX window line with
// the command's hh:mm:ss, whichever offset it was for, and the 2 characters
// before it; the duplicate-ACK check looks only at the document's first
// case-insensitive match; RX.ACTIVITY and the RX window run only on the
// "forced" ticks (seconds divisible by 13, 15 or 17, or anything decoded
// since the last tick), as m_rxDirty and m_rxDisplayDirty are never set;
// m_rxDirectedCache is never filled, so isDirectedOffset is never true;
// QString::arg's chaining (a %n in decoded text can be replaced by a later
// .arg) through qstr::arg; QDateTime::secsTo truncates the ms difference
// towards zero and an invalid time is 0 seconds from anything and earlier
// than any valid one.
//
// Strings are js8_text's (std::string of Latin-1 bytes, one per QChar) with
// three characters JS8Call uses that Latin-1 has not, given bytes no
// decoded text holds (the decoder's alphabet and the JSC words have none of
// 0x80-0x9F): EOT U+2662 '♢' is 0x80, the idle marker MFI is two U+2026 '…'
// (0x81 each), and the RX window's line separator U+2028 (a "\n" in the
// text, shown as <br/>) is 0x82. to_utf8() converts for output; the
// checksums hash the text as UTF-8, with the real characters, as the
// reference does.
//
// The clock is the caller's: every call takes the UTC ms "now" is (the
// oracle's is the stream's time: a run's decodes at the run's start, the
// ticks at each whole second). decoded() takes every Decoded event, the
// dedupe's repeats too (the dedupe here is the reference's, the stream's a
// copy of it, so a repeat the stream marks dropped is dropped here too),
// between decode_started() and decode_done(); tick() is guiUpdate's timer
// (JS8Call's runs every 100 ms; the work is done once a second, at the
// first call in a new second). What it makes goes to a Listener, one call
// per line of the oracle's output, in its order; js8-decode --assemble
// prints those lines (assembler_oracle, js8_oracle.h) byte for byte as
// js8ref-assemble.
//
// State is never trimmed, as in JS8Call (which clears it only on a band
// change or when asked, clearActivity, and never caps its RX window; call
// activity is not aged, CallsignAging being 0): the RX window, call
// activity, the heard graph and the RX window's block numbers grow with
// uptime, and the RX window's searches (the duplicate-ACK check, the
// directed display's deletion) scan the whole document each decode. A
// long-running user must bound it: a new Assembler on a band change, as
// clearActivity would, or on a schedule.
//
// Contains JS8Call code (GPLv3; mainwindow.cpp (C) 2018
// Jordan Sherer <kn4crd@gmail.com>, after WSJT-X).
#pragma once

#include <cstdint>
#include <deque>
#include <functional>
#include <map>
#include <set>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#include "js8_decoder.h"
#include "js8_text.h"

namespace skimmer::js8 {

// An invalid QDateTime (QDateTime{}): earlier than every valid time.
constexpr int64_t NO_TIME = INT64_MIN;

namespace asmtext {
constexpr char EOT = '\x80';       // U+2662, Configuration's default "EOTCharacter"
constexpr char ELLIPSIS = '\x81';  // U+2026; MFI ("MFICharacter") is two
constexpr char LINE_SEP = '\x82';  // U+2028 (QChar::LineSeparator)
inline const std::string MFI = std::string(2, ELLIPSIS);
// Latin-1 and the three above to UTF-8.
std::string to_utf8(const std::string& s);
// The oracle's quoting (fmt.h q()) of to_utf8(s).
std::string quote(const std::string& s);
}  // namespace asmtext

// The settings the receive side reads (Configuration.cpp's defaults), and
// the GUI state it reads that the oracle fixes.
struct AssemblerConfig {
    std::string my_callsign;              // "MyCall", default ""
    std::string my_grid;                  // "MyGrid" (trimmed when read)
    std::vector<std::string> my_groups;   // "MyGroups", default {}
    int activity_aging = 2;               // "ActivityAging", minutes (0: never)
    bool spot_to_reporting_networks = true;  // "PSKReporter" (and the rig online)
    bool spot_to_aprs = true;             // "SpotToAPRS"
    std::vector<std::string> spot_blacklist;  // "SpotBlacklist"
    bool avoid_allcall = false;           // "AvoidAllcall"
    std::vector<std::string> auto_whitelist;  // "AutoWhitelist", default {}
    std::vector<std::string> auto_blacklist;  // "AutoBlacklist", default {}
    bool relay_off = false;               // "RelayOFF"
    bool show_band_heartbeats = true;     // "Show Band Heartbeats and ACKs"
    int freq = 1500;                      // freq(): the selected offset
    int dial = 7078000;                   // dialFrequency()
    // m_secBandChanged: when the dial was last set (UTC ms, kept in seconds).
    int64_t band_changed_ms = 0;
    int tr_period = 15;                   // m_TRperiod: the selected submode's (Normal)
};

// QTextEdit's document as the RX window uses it: a list of blocks (lines),
// block 0 empty to start with, and the edits writeMessageTextToUI and
// processCommandActivity make, as Qt 6 makes them (QTextCursor's
// insertBlock/insertText/deletePreviousChar, insertHtml's whitespace
// collapsing, QTextDocument::find's case-insensitive search with nbsp read
// as a space). Differential-tested against a real QTextEdit.
class RxWindow {
public:
    RxWindow() : blocks_(1) {}
    const std::vector<std::string>& blocks() const { return blocks_; }

    // writeMessageTextToUI (mainwindow.cpp 5083-5143): text for offset freq
    // at time (hh:mm:ss, "" for an invalid time) appended to block `block`
    // (if it is not -1 and has no EOT) or written as a new line; returns the
    // block the cursor ends in.
    int writeMessageTextToUI(const std::string& time, const std::string& text, int freq, int block,
                             const std::string& eot);
    // processCommandActivity's overwrite: find(time, FindBackward) from the
    // end, and if found its line and the 2 characters before it deleted.
    bool deleteLastLineWith(const std::string& time);

private:
    struct Pos {
        int block;
        int col;
    };
    bool findBackwardFromEnd(const std::string& needle, Pos& at) const;
    bool findForward(const std::string& needle, Pos& at) const;
    void deletePreviousChar(Pos& c);
    Pos insertText(Pos c, const std::string& text);
    Pos insertHtmlLine(Pos c, const std::string& html_source_text);

    std::vector<std::string> blocks_;
};

class Assembler {
public:
    // mainwindow.h 505-561.
    struct CallDetail {
        std::string call;
        std::string through;
        std::string grid;
        int dial = 0;
        int offset = 0;
        int64_t cqTimestamp = NO_TIME;
        int64_t ackTimestamp = NO_TIME;
        int64_t utcTimestamp = NO_TIME;
        int snr = 0;
        int bits = 0;
        float tdrift = 0;
        int submode = 0;
    };
    struct CommandDetail {
        bool isCompound = false;
        bool isBuffered = false;
        std::string from;
        std::string to;
        std::string cmd;
        int dial = 0;
        int offset = 0;
        int64_t utcTimestamp = NO_TIME;
        int snr = 0;
        int bits = 0;
        std::string grid;
        std::string text;
        std::string extra;
        float tdrift = 0;
        int submode = 0;
        std::string relayPath;
    };
    struct ActivityDetail {
        bool isLowConfidence = false;
        bool isCompound = false;
        bool isDirected = false;
        bool isBuffered = false;
        int bits = 0;
        int dial = 0;
        int offset = 0;
        std::string text;
        int64_t utcTimestamp = NO_TIME;
        int snr = 0;
        bool shouldDisplay = false;
        float tdrift = 0;
        int submode = 0;
    };
    struct MessageBuffer {
        CommandDetail cmd;
        std::deque<CallDetail> compound;
        std::vector<ActivityDetail> msgs;
    };

    // What the receive side does, one struct per kind of the oracle's line
    // (oracle README "js8ref-assemble"), each with the time it happened.
    struct Frame {  // FRAME: a decode accepted by the dedupe (all = its ALL.TXT line)
        int64_t now;
        const DecodedText& text;
        std::string all;
    };
    struct Dup {  // DUP: dropped by the dedupe (seen: when first accepted)
        int64_t now;
        const event::Decoded& event;
        const DecodedText& text;
        int64_t seen;
    };
    struct BandMove {  // BANDMOVE: an offset's band activity moved to a drifted one
        int64_t now;
        int from, to;
    };
    struct Buffer {  // BUF: the message buffers' life
        enum Kind { ClearFirst, Data, Cmd, Move, ResolveFrom, ResolveTo, CloseCompound, AgeLast, Expire, Complete };
        Buffer(int64_t now_ms, Kind k) : now(now_ms), kind(k) {}
        int64_t now;
        Kind kind;
        int offset = 0;  // Move: to
        int prev = 0;    // ClearFirst: the buffer's offset; Move: from
        int bits = 0;
        std::string text;                 // Data
        std::string from, to, cmd, extra; // Cmd, CloseCompound, Expire, Complete
        std::string call;                 // Resolve*
        int64_t latest = NO_TIME;         // AgeLast, Expire
        int compound = 0, msgs = 0;       // Expire, Complete (msgs)
        bool valid = false;               // Complete
        int checksumSize = -1;
        std::string checksum, message;
    };
    struct Compound {  // COMPOUND: a compound (non-heartbeat) frame buffered
        int64_t now;
        CallDetail cd;
        int queued;
    };
    struct HbCq {  // HB / CQ: a heartbeat or CQ queued as a command
        int64_t now;
        bool cq;
        CommandDetail cmd;
    };
    struct Idle {  // IDLE: the idle marker appended to an offset
        int64_t now;
        int offset;
        int64_t utc;
        bool buffered;
    };
    struct RxActivity {  // RXACT: an RX.ACTIVITY item (as sent) and what the RX window did
        enum Disp { Show, Hide, SkipPartial, SkipHb };
        int64_t now;
        ActivityDetail item;
        bool buffered;
        Disp disp;
    };
    struct CmdSkip {  // CMDSKIP: a command dropped (a <....> left, or not allowed)
        int64_t now;
        bool partial;
        CommandDetail cmd;
    };
    struct Directed {  // DIRECTED: RX.DIRECTED (display: its TEXT, EOT included)
        int64_t now;
        CommandDetail cmd;
        bool toMe, allcall, group;
        std::string display;
    };
    struct Relay {  // RELAY: what the relay branch of processCommandActivity did
        enum Kind { Forward, Requeue, Ack };
        int64_t now;
        Kind kind;
        CommandDetail cmd;  // Requeue: the command put at the front of the queue
        StringList path;    // parseRelayPathCallsigns (Requeue, Ack)
    };
    struct Call {  // CALL: logCallActivity storing (after its grid/ack/cq merge)
        int64_t now;
        CallDetail cd;
        bool spot, isNew;
    };
    struct Heard {  // HEARD: logHeardGraph
        int64_t now;
        std::string from, to, me;
    };
    struct SpotCmd {  // SPOTCMD: spotCmd (spot.js8call.com RX.DIRECTED)
        int64_t now;
        std::string cmdStr;
        CommandDetail cmd;
    };
    struct AprsGrid {  // APRSGRID: spotAprsGrid
        int64_t now;
        std::string by, from, grid, comment;
    };
    struct AprsCmd {  // APRSCMD: spotAprsCmd
        int64_t now;
        std::string by, from, text;
    };
    struct SpotHold {  // SPOTHOLD: processSpots waiting after a dial change
        int64_t now;
        int queued;
        int sinceBandChange;
    };
    struct Spot {  // SPOT: processSpots (spot client, PSK Reporter, RX.SPOT)
        int64_t now;
        CallDetail cd;
        bool spotclient, pskreporter;
    };
    struct BandRow {  // BAND: a band activity row, when anything but its age changed
        int offset;
        std::string age;     // since(): "now", "15s", "2m", ...
        std::string snr;     // "-12 dB" ("" if formatSNR is)
        std::string tdrift;  // "-20 ms"
        std::string sub;     // N F T S
        int64_t last;        // the last shown item's time
        bool mycall, cq;     // the row's highlights
        std::string text;    // the shown items joined
    };
    struct Band {
        int64_t now;
        const BandRow& row;
    };
    struct BandGone {  // BANDGONE: a row no longer shown
        int64_t now;
        int offset;
    };
    struct Text {  // TEXT: an RX window block changed after a tick
        int64_t now;
        int block;
        const std::string& text;
    };
    struct TextCut {  // TEXTCUT: the RX window got shorter
        int64_t now;
        int blocks;
    };

    class Listener {
    public:
        virtual ~Listener() = default;
        virtual void frame(const Frame&) {}
        virtual void dup(const Dup&) {}
        virtual void bandMove(const BandMove&) {}
        virtual void buffer(const Buffer&) {}
        virtual void compound(const Compound&) {}
        virtual void hbCq(const HbCq&) {}
        virtual void idle(const Idle&) {}
        virtual void rxActivity(const RxActivity&) {}
        virtual void cmdSkip(const CmdSkip&) {}
        virtual void directed(const Directed&) {}
        virtual void relay(const Relay&) {}
        virtual void call(const Call&) {}
        virtual void heard(const Heard&) {}
        virtual void spotCmd(const SpotCmd&) {}
        virtual void aprsGrid(const AprsGrid&) {}
        virtual void aprsCmd(const AprsCmd&) {}
        virtual void spotHold(const SpotHold&) {}
        virtual void spot(const Spot&) {}
        virtual void band(const Band&) {}
        virtual void bandGone(const BandGone&) {}
        virtual void text(const Text&) {}
        virtual void textCut(const TextCut&) {}
    };

    explicit Assembler(AssemblerConfig config = {}, Listener* listener = nullptr);

    const AssemblerConfig& config() const { return config_; }
    void set_listener(Listener* l) { out_ = l; }
    // The dial moved (onRigStatus 7559-7562): m_secBandChanged set if it did.
    void set_dial(int dial, int64_t now_ms);

    // A decoder run starting (decodeBusy: m_decoderBusyFreq = the dial).
    void decode_started(int64_t now_ms);
    // A Decoded event (processDecodeEvent): false if the dedupe dropped it.
    bool decoded(const event::Decoded& e, int64_t now_ms);
    // The run done (decodeDone): the dedupe cache pruned.
    void decode_done(int64_t now_ms);
    // guiUpdate's timer: the once-a-second work at the first call in a second.
    void tick(int64_t now_ms);

    // State, as the tables would show it.
    const std::map<std::string, CallDetail>& call_activity() const { return m_callActivity; }
    const std::map<int, std::vector<ActivityDetail>>& band_activity() const { return m_bandActivity; }
    const std::map<int, MessageBuffer>& message_buffers() const { return m_messageBuffer; }
    const std::map<int, BandRow>& band_rows() const { return m_bandRows; }
    const RxWindow& rx_window() const { return rx_; }
    const std::map<std::string, std::set<std::string>>& heard_outgoing() const { return m_heardGraphOutgoing; }
    const std::map<std::string, std::set<std::string>>& heard_incoming() const { return m_heardGraphIncoming; }

private:
    struct FrameCacheKeyHash {
        std::size_t operator()(const std::pair<int, std::string>& k) const noexcept;
    };

    int freq() const { return config_.freq; }
    int dialFrequency() const { return config_.dial; }
    std::string my_callsign() const { return config_.my_callsign; }
    std::string my_grid() const;
    bool inGroups(const std::string& s) const;
    bool blacklisted(const std::string& call) const;
    bool spot_to_aprs() const { return config_.spot_to_reporting_networks && config_.spot_to_aprs; }

    bool hasExistingMessageBuffer(int submode, int offset, bool drift, int* pPrevOffset);
    void logCallActivity(CallDetail d, bool spot);
    void logHeardGraph(const std::string& from, const std::string& to);
    bool spotReport(const std::string& callsign) const;
    void spotCmd(const CommandDetail& cmd);
    void spotAprsCmd(const CommandDetail& cmd);
    void spotAprsGrid(int dial, int offset, int snr, const std::string& callsign, const std::string& grid);
    bool pskLogReport(const std::string& callsign) const;

    void processActivity(bool force);
    void processIdleActivity();
    void processRxActivity();
    void processCompoundActivity();
    void processBufferedActivity();
    void processCommandActivity();
    static StringList parseRelayPathCallsigns(const std::string& from, const std::string& text);
    void processSpots();
    void displayActivity(bool force);
    void displayBandActivity();
    bool isDirectedOffset(int offset, bool* pIsAllCall);
    void clearOffsetDirected(int offset);
    bool isMyCallIncluded(const std::string& text) const;
    static bool isAllCallIncluded(const std::string& text);
    bool isGroupCallIncluded(const std::string& text) const { return inGroups(text); }
    void displayTextForFreq(const std::string& text, int freq, int64_t date, bool isTx, bool isNewLine, bool isLast);
    void printTextChanges();

    AssemblerConfig config_;
    Listener* out_;
    Listener none_;
    Listener& out() { return out_ ? *out_ : none_; }

    int64_t now_ = 0;  // "now" of the call in progress
    int m_sec0 = -1;
    bool m_transmitting = false;
    bool m_rxDirty = false;         // uninitialised in the reference, never set: false
    bool m_rxDisplayDirty = false;  // likewise
    int64_t m_secBandChanged = 0;
    int m_decoderBusyFreq = 0;
    std::unordered_map<std::pair<int, std::string>, int64_t, FrameCacheKeyHash> m_messageDupeCache;
    std::deque<ActivityDetail> m_rxActivityQueue;
    std::deque<CommandDetail> m_rxCommandQueue;
    std::deque<CallDetail> m_rxCallQueue;
    struct CachedDirectedType {
        bool isAllcall;
        int64_t date;
    };
    std::map<int, CachedDirectedType> m_rxDirectedCache;  // QCache, never filled on receive
    std::map<int, int> m_rxFrameBlockNumbers;
    std::map<int, std::vector<ActivityDetail>> m_bandActivity;
    std::map<int, MessageBuffer> m_messageBuffer;
    int m_lastClosedMessageBufferOffset = 0;
    std::map<std::string, CallDetail> m_callActivity;
    std::map<std::string, std::set<std::string>> m_heardGraphOutgoing;
    std::map<std::string, std::set<std::string>> m_heardGraphIncoming;
    RxWindow rx_;
    // The oracle's output state: the rows and RX window blocks last shown.
    std::map<int, BandRow> m_bandRows;
    std::vector<std::string> m_textBlocks{std::string()};
};

}  // namespace skimmer::js8
