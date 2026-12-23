// hl2tool - Hermes-Lite 2 network gateware flasher and EEPROM network configuration.
//
// Protocol details come from the Hermes-Lite2 gateware (gateware/rtl/dsopenhpsdr1.v,
// usopenhpsdr1.v, asmi_interface.v, remote_update.v, i2c.v, control.v,
// ethernet/network.v) and software/hermeslite/hermeslite.py.
//
// Gateware update (UDP port 1024, radio must not be streaming):
//   erase:   EF FE 03 02 + 56 x 00               -> reply type 0x03 when erase is complete
//   program: EF FE 03 01 <u32 BE block count> <256 data bytes>
//                                                -> reply type 0x04 after each block
//   After the final block the FPGA reloads itself from flash (application image at
//   0x100000). The factory image at 0x000000 is never touched; the HL2 falls back to it
//   if the application image is bad, or if both CW jack contacts are grounded at power-up.
//
// Network settings live in the MCP4662 EEPROM and are read only at power-up/reload:
//   reg 0x06 config: 0x80 use static IP, 0x40 use alternate MAC, 0x20 try DHCP first
//   reg 0x08..0x0b static IP, reg 0x0c/0x0d last two MAC bytes (00:1C:C0:A2:xx:yy)
// They are read and written with I2C commands on UDP port 1025 (unicast only).
//
// `flash --latest` downloads a gateware image from this repository's newest GitHub release
// with the system's curl (macOS, Linux and Windows 10 on have one: no TLS library linked in), and checks it against the release's
// SHA256SUMS before flashing it.

#ifdef _WIN32
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <iphlpapi.h>
#include <io.h>
#else
#include <arpa/inet.h>
#include <netinet/in.h>
#include <poll.h>
#include <spawn.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

#include <array>
#include <cctype>
#include <cerrno>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <functional>
#include <iostream>
#include <iterator>
#include <optional>
#include <random>
#include <stdexcept>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#ifndef _WIN32
extern char** environ;
#endif

namespace {

// ------------------------------------------------------------------------ Windows and the rest
#ifdef _WIN32
using Socket = SOCKET;
constexpr Socket kNoSocket = INVALID_SOCKET;
constexpr const char* kNullDevice = "NUL";
constexpr const char* kSeparator = "\\";

std::string win_error(DWORD e) {
  char s[512];
  DWORD n = FormatMessageA(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr, e, 0, s, sizeof s, nullptr);
  while (n > 0 && (s[n - 1] == '\r' || s[n - 1] == '\n' || s[n - 1] == ' ')) --n;
  return n ? std::string(s, n) : "Windows error " + std::to_string(e);
}
int net_errno() { return WSAGetLastError(); }
std::string net_error(int e) { return win_error(DWORD(e)); }
bool interrupted(int) { return false; }
void close_socket(Socket s) { ::closesocket(s); }
int poll_socket(pollfd* p, int ms) { return ::WSAPoll(p, 1, ms); }
bool stdin_is_terminal() { return _isatty(_fileno(stdin)) != 0; }

struct NetStart {
  NetStart() {
    WSADATA d;
    if (int e = WSAStartup(MAKEWORD(2, 2), &d)) throw std::runtime_error("Can't start Windows networking: " + win_error(DWORD(e)));
  }
  ~NetStart() { WSACleanup(); }
};

// The indexes of the network interfaces that are up and have an IPv4 address (not loopback).
std::vector<DWORD> interfaces() {
  constexpr ULONG flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
  std::vector<uint64_t> buf(4096);  // (aligned)
  std::vector<DWORD> out;
  for (int i = 0; i < 4; ++i) {
    ULONG size = ULONG(buf.size() * sizeof buf[0]);
    auto* a = reinterpret_cast<IP_ADAPTER_ADDRESSES*>(buf.data());
    const ULONG e = GetAdaptersAddresses(AF_INET, flags, nullptr, a, &size);
    if (e == ERROR_BUFFER_OVERFLOW) {
      buf.resize(size / sizeof buf[0] + 512);
      continue;
    }
    if (e != NO_ERROR) break;
    for (; a; a = a->Next)
      if (a->OperStatus == IfOperStatusUp && a->IfType != IF_TYPE_SOFTWARE_LOOPBACK && a->IfIndex && a->FirstUnicastAddress)
        out.push_back(a->IfIndex);
    break;
  }
  return out;
}
#else
using Socket = int;
constexpr Socket kNoSocket = -1;
constexpr const char* kNullDevice = "/dev/null";
constexpr const char* kSeparator = "/";

int net_errno() { return errno; }
std::string net_error(int e) { return std::strerror(e); }
bool interrupted(int e) { return e == EINTR; }
void close_socket(Socket s) { ::close(s); }
int poll_socket(pollfd* p, int ms) { return ::poll(p, 1, ms); }
bool stdin_is_terminal() { return isatty(STDIN_FILENO); }
struct NetStart {};
#endif

using Clock = std::chrono::steady_clock;
using std::chrono::milliseconds;
using std::chrono::seconds;

constexpr const char* kDefaultIp = "192.168.9.67";
constexpr uint16_t kPortMain = 1024;  // openHPSDR protocol 1: discovery, gateware update
constexpr uint16_t kPortAlt = 1025;   // HL2 extended command/response port
constexpr size_t kReplyLen = 60;

// Reply type (byte 2 of a 60-byte reply).
constexpr uint8_t kTypeIdle = 0x02;
constexpr uint8_t kTypeRunning = 0x03;  // also means "erase complete" during an update
constexpr uint8_t kTypeSendMore = 0x04;

constexpr uint8_t kRadioIdHermesLite = 0x06;
constexpr uint8_t kMacPrefix[4] = {0x00, 0x1c, 0xc0, 0xa2};

// The update region is 0x100000-0x1FFFFF of the configuration flash (asmi_interface.v).
constexpr size_t kMaxImageSize = 0x100000;
// Block acknowledgements that may go astray (to another host) before programming stops.
constexpr unsigned kMaxAstray = 32;
constexpr size_t kBlockSize = 256;

// Command addresses and MCP4662 EEPROM registers.
constexpr uint8_t kCmdI2c2 = 0x3d;
constexpr uint8_t kCmdReset = 0x3a;
constexpr uint8_t kRegConfig = 0x06;
constexpr uint8_t kRegStaticIp0 = 0x08;  // 0x08..0x0b
constexpr uint8_t kRegMacHi = 0x0c;
constexpr uint8_t kRegMacLo = 0x0d;
constexpr uint8_t kCfgStaticIp = 0x80;
constexpr uint8_t kCfgAltMac = 0x40;
constexpr uint8_t kCfgDhcpFirst = 0x20;
constexpr uint8_t kCfgReported = 0xe0;  // the only config bits the gateware uses and reports

const char* kFactoryHint =
    "If it doesn't come back, power it up with both CW key contacts (tip and ring) grounded,\n"
    "like holding both paddles: that starts the factory gateware and ignores the EEPROM\n"
    "IP/MAC settings. Then find it with `hl2tool discover` and flash again.";

struct Options {
  in_addr ip{};
  std::string ip_str = kDefaultIp;
  bool yes = false;
  bool force = false;
  bool reboot = false;
  bool dhcp_first = false;
  bool latest = false;
};

struct Reply {
  in_addr from{};
  uint16_t from_port = 0;
  uint8_t type = 0;
  std::array<uint8_t, 6> mac{};
  uint8_t gw_major = 0;
  uint8_t gw_minor = 0;
  uint8_t caps = 0;  // kiwi-offload gateware (minor >= 200): bit 0 = transmit
  uint8_t radio_id = 0;
  uint8_t eeprom_cfg = 0;  // bits 7:5 of EEPROM reg 0x06 as loaded at power-up
  std::array<uint8_t, 4> static_ip{};
  std::array<uint8_t, 2> alt_mac{};
  uint8_t receivers = 0;
  uint8_t board_id = 0;
  uint32_t response_data = 0;
  bool has_diag = false;  // TX gateware 74.203 on: start-up and clock counts since it started (gateware/tx/protocol.md)
  std::array<uint8_t, 3> diag{};
  uint32_t clk_count = 0;  // 74.204 on: AD9866 clock-pin cycles in 2^20 of the PHY's 125 MHz (0: not given)
};

std::string fmt_mac(const std::array<uint8_t, 6>& m) {
  char s[18];
  std::snprintf(s, sizeof s, "%02x:%02x:%02x:%02x:%02x:%02x", m[0], m[1], m[2], m[3], m[4], m[5]);
  return s;
}

std::array<uint8_t, 6> hl2_mac(uint8_t hi, uint8_t lo) {
  return {kMacPrefix[0], kMacPrefix[1], kMacPrefix[2], kMacPrefix[3], hi, lo};
}

std::string fmt_ip(in_addr a) {
  char s[INET_ADDRSTRLEN];
  inet_ntop(AF_INET, &a, s, sizeof s);
  return s;
}

std::string fmt_ip(const uint8_t b[4]) {
  return std::to_string(b[0]) + "." + std::to_string(b[1]) + "." + std::to_string(b[2]) + "." + std::to_string(b[3]);
}

bool parse_reply(const uint8_t* b, size_t n, Reply& r) {
  if (n < kReplyLen || b[0] != 0xef || b[1] != 0xfe) return false;
  r.type = b[2];
  if (r.type != kTypeIdle && r.type != kTypeRunning && r.type != kTypeSendMore) return false;
  std::memcpy(r.mac.data(), b + 0x03, 6);
  r.gw_major = b[0x09];
  r.radio_id = b[0x0a];
  r.eeprom_cfg = b[0x0b];
  std::memcpy(r.static_ip.data(), b + 0x0d, 4);
  std::memcpy(r.alt_mac.data(), b + 0x11, 2);
  r.receivers = b[0x13];
  r.board_id = b[0x14] & 0x3f;
  r.gw_minor = b[0x15];
  r.caps = b[0x16];
  r.response_data = (uint32_t(b[0x17]) << 24) | (uint32_t(b[0x18]) << 16) |
                    (uint32_t(b[0x19]) << 8) | uint32_t(b[0x1a]);
  r.has_diag = r.gw_minor >= 200 && (b[0x24] == 0xd1 || b[0x24] == 0xd2);
  if (r.has_diag) std::memcpy(r.diag.data(), b + 0x25, 3);
  if (r.has_diag && b[0x24] == 0xd2) {  // Gray-coded
    uint32_t g = (uint32_t(b[0x28]) << 16) | (b[0x29] << 8) | b[0x2a];
    for (uint32_t s = g >> 1; s; s >>= 1) g ^= s;
    r.clk_count = g;
  }
  return true;
}

class Udp {
 public:
  Udp() {
    fd_ = ::socket(AF_INET, SOCK_DGRAM, 0);
    if (fd_ == kNoSocket) throw std::runtime_error("socket: " + net_error(net_errno()));
    int one = 1;
    ::setsockopt(fd_, SOL_SOCKET, SO_BROADCAST, reinterpret_cast<const char*>(&one), sizeof one);
#ifdef _WIN32
    // Otherwise a host that answers "port unreachable" (the radio's address given to another, say) makes the next
    // receives fail.
    BOOL off = FALSE;
    DWORD got = 0;
    ::WSAIoctl(fd_, _WSAIOW(IOC_VENDOR, 12) /* SIO_UDP_CONNRESET */, &off, sizeof off, nullptr, 0, &got, nullptr, nullptr);
#endif
    sockaddr_in a{};
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_ANY);
    if (::bind(fd_, reinterpret_cast<sockaddr*>(&a), sizeof a) < 0) {
      const int e = net_errno();
      close_socket(fd_);
      throw std::runtime_error("bind: " + net_error(e));
    }
  }
  ~Udp() { close_socket(fd_); }
  Udp(const Udp&) = delete;
  Udp& operator=(const Udp&) = delete;

  void send(in_addr ip, uint16_t port, const std::vector<uint8_t>& pkt) {
    sockaddr_in a{};
    a.sin_family = AF_INET;
    a.sin_addr = ip;
    a.sin_port = htons(port);
    const auto n = ::sendto(fd_, reinterpret_cast<const char*>(pkt.data()), pkt.size(), 0, reinterpret_cast<sockaddr*>(&a), sizeof a);
    if (n < 0 || size_t(n) != pkt.size())
      throw std::runtime_error("sendto " + fmt_ip(ip) + ":" + std::to_string(port) + ": " + net_error(net_errno()));
  }

  // Send to a broadcast address. Windows sends 255.255.255.255 to one network only, the one it likes best (with a
  // virtual machine's or a VPN's adapter, often not the radio's): it goes to each in turn there.
  void broadcast(in_addr ip, uint16_t port, const std::vector<uint8_t>& pkt) {
#ifdef _WIN32
    if (ip.s_addr == htonl(INADDR_BROADCAST)) {
      constexpr int kIpUnicastIf = 31;  // IP_UNICAST_IF: the interface's index, in network byte order
      bool sent = false;
      for (const DWORD i : interfaces()) {
        const DWORD n = htonl(i);
        if (::setsockopt(fd_, IPPROTO_IP, kIpUnicastIf, reinterpret_cast<const char*>(&n), sizeof n) != 0) continue;
        try {
          send(ip, port, pkt);
          sent = true;
        } catch (const std::exception&) {
        }
      }
      const DWORD any = 0;
      ::setsockopt(fd_, IPPROTO_IP, kIpUnicastIf, reinterpret_cast<const char*>(&any), sizeof any);
      if (sent) return;
    }
#endif
    send(ip, port, pkt);
  }

  // Wait for a valid HL2 reply. `from` restricts the source IP, `port` (if nonzero) the
  // source port, and `want_type` (if nonzero) the reply type. Other packets are ignored.
  std::optional<Reply> recv(std::optional<in_addr> from, uint16_t port, uint8_t want_type,
                            milliseconds timeout) {
    const auto deadline = Clock::now() + timeout;
    uint8_t buf[2048];
    for (;;) {
      auto left = std::chrono::duration_cast<milliseconds>(deadline - Clock::now()).count();
      if (left < 0) return std::nullopt;
      pollfd p{fd_, POLLIN, 0};
      int pr = poll_socket(&p, static_cast<int>(left));
      if (pr < 0 && interrupted(net_errno())) continue;
      if (pr <= 0) return std::nullopt;
      sockaddr_in src{};
      socklen_t sl = sizeof src;
      const auto n = ::recvfrom(fd_, reinterpret_cast<char*>(buf), sizeof buf, 0, reinterpret_cast<sockaddr*>(&src), &sl);
      if (n < 0) continue;
      Reply r;
      if (!parse_reply(buf, static_cast<size_t>(n), r)) continue;
      r.from = src.sin_addr;
      r.from_port = ntohs(src.sin_port);
      if (from && from->s_addr != src.sin_addr.s_addr) continue;
      if (port && port != r.from_port) continue;
      if (want_type && want_type != r.type) continue;
      return r;
    }
  }

  // Discard anything already queued (stale or duplicate replies).
  void drain() {
    uint8_t buf[2048];
    for (;;) {
      pollfd p{fd_, POLLIN, 0};
      if (poll_socket(&p, 0) <= 0 || ::recv(fd_, reinterpret_cast<char*>(buf), sizeof buf, 0) < 0) return;
    }
  }

 private:
  Socket fd_ = kNoSocket;
};

std::vector<uint8_t> discovery_packet() {
  std::vector<uint8_t> p(kReplyLen, 0);
  p[0] = 0xef, p[1] = 0xfe, p[2] = 0x02;
  return p;
}

std::vector<uint8_t> command_packet(uint8_t addr, const std::array<uint8_t, 4>& c) {
  std::vector<uint8_t> p(kReplyLen, 0);
  p[0] = 0xef, p[1] = 0xfe, p[2] = 0x05, p[3] = 0x7f, p[4] = uint8_t(addr << 1);
  std::copy(c.begin(), c.end(), p.begin() + 5);
  return p;
}

enum class Restart { kOk, kNeverWentDown, kNotBack };

class Radio {
 public:
  explicit Radio(in_addr ip) : ip_(ip) {}

  Udp& udp() { return udp_; }
  in_addr ip() const { return ip_; }

  std::optional<Reply> discover(uint16_t port = kPortMain, int attempts = 3) {
    for (int i = 0; i < attempts; ++i) {
      udp_.drain();
      udp_.send(ip_, port, discovery_packet());
      if (auto r = udp_.recv(ip_, port, 0, milliseconds(1000))) return r;
    }
    return std::nullopt;
  }

  Reply discover_or_throw() {
    auto r = discover();
    if (!r) throw std::runtime_error("No reply from " + fmt_ip(ip_) + " on UDP port 1024. Is the HL2 powered up and reachable?\n"
                             "It also doesn't answer while SDR software (e.g. SparkSDR) is streaming from it: close that first.");
    return *r;
  }

  // Send a command on port 1025 and return the reply. The gateware sends no reply if
  // the I2C bus is busy, so retry; every command used here is safe to repeat.
  Reply command(uint8_t addr, const std::array<uint8_t, 4>& c) {
    for (int i = 0; i < 4; ++i) {
      udp_.drain();
      udp_.send(ip_, kPortAlt, command_packet(addr, c));
      if (auto r = udp_.recv(ip_, kPortAlt, 0, milliseconds(600))) return *r;
    }
    throw std::runtime_error("No reply from " + fmt_ip(ip_) + " on UDP port 1025.");
  }

  uint8_t eeprom_read(uint8_t reg) {
    Reply r = command(kCmdI2c2, {0x07, 0xac, uint8_t(((reg << 4) & 0xff) | 0x0c), 0x00});
    return uint8_t((r.response_data >> 8) & 0xff);
  }

  // Gateware built without EXTENDED_RESP (e.g. 72.x cicrx) executes port-1025 commands
  // but never replies, so EEPROM reads are impossible there. Returns nullopt in that case.
  std::optional<uint8_t> try_eeprom_read(uint8_t reg) {
    const auto c = command_packet(kCmdI2c2, {0x07, 0xac, uint8_t(((reg << 4) & 0xff) | 0x0c), 0x00});
    for (int i = 0; i < 3; ++i) {
      udp_.drain();
      udp_.send(ip_, kPortAlt, c);
      if (auto r = udp_.recv(ip_, kPortAlt, 0, milliseconds(400))) return uint8_t((r->response_data >> 8) & 0xff);
    }
    return std::nullopt;
  }

  void eeprom_write(uint8_t reg, uint8_t value) {
    command(kCmdI2c2, {0x06, 0xac, uint8_t((reg << 4) & 0xff), value});
    // MCP4662 non-volatile write cycle is up to 10 ms; the I2C ack does not wait for it.
    std::this_thread::sleep_for(milliseconds(50));
  }

  // Write without waiting for a reply, for gateware that never replies on port 1025.
  // Sent twice (writes are idempotent) in case one datagram is lost.
  void eeprom_write_blind(uint8_t reg, uint8_t value) {
    const auto c = command_packet(kCmdI2c2, {0x06, 0xac, uint8_t((reg << 4) & 0xff), value});
    for (int i = 0; i < 2; ++i) {
      udp_.send(ip_, kPortAlt, c);
      std::this_thread::sleep_for(milliseconds(100));
    }
  }

  // Ask the gateware to reload the FPGA from flash. Ignored by the gateware while streaming.
  void reboot() {
    udp_.drain();
    udp_.send(ip_, kPortAlt, command_packet(kCmdReset, {0x00, 0x00, 0x00, 0x01}));
  }

  // Wait for the radio to restart: first it must stop answering at its current IP
  // (a restart takes it off the network for several seconds), then a reply that `match`
  // accepts must arrive, by unicast to the old IP or by broadcast (the IP may change).
  // Requiring the silence first means the old gateware can't be mistaken for the new.
  std::pair<Restart, std::optional<Reply>> wait_for_restart(const std::function<bool(const Reply&)>& match,
                                                           seconds down_timeout, seconds up_timeout) {
    in_addr bcast{};
    bcast.s_addr = htonl(INADDR_BROADCAST);
    const auto start = Clock::now();
    auto down_at = start;
    bool down = false;
    int silent_windows = 0;
    for (;;) {
      const auto now = Clock::now();
      if (!down && now - start > down_timeout) return {Restart::kNeverWentDown, std::nullopt};
      if (down && now - down_at > up_timeout) return {Restart::kNotBack, std::nullopt};
      udp_.drain();
      try {
        udp_.send(ip_, kPortMain, discovery_packet());
        if (down) udp_.broadcast(bcast, kPortMain, discovery_packet());
      } catch (const std::exception&) {
        // Expected while the radio is off the network (e.g. "host is down").
      }
      bool heard_old = false;
      const auto window = Clock::now() + milliseconds(300);
      for (;;) {
        auto left = std::chrono::duration_cast<milliseconds>(window - Clock::now());
        if (left.count() <= 0) break;
        auto r = udp_.recv(std::nullopt, kPortMain, 0, left);
        if (!r) break;
        if (r->from.s_addr == ip_.s_addr) heard_old = true;
        // While waiting for a DHCP lease the HL2 answers broadcasts from 0.0.0.0; it
        // isn't usable until it has an address, so keep waiting.
        if (down && r->from.s_addr != htonl(INADDR_ANY) && match(*r)) return {Restart::kOk, r};
      }
      if (!down) {
        silent_windows = heard_old ? 0 : silent_windows + 1;
        if (silent_windows >= 3) {  // ~1 s of silence; a restart measured ~6 s
          down = true;
          down_at = Clock::now();
        }
      }
    }
  }

 private:
  in_addr ip_;
  Udp udp_;
};

void print_info(const Reply& r) {
  const char* state = r.type == kTypeIdle ? "idle" : r.type == kTypeRunning ? "streaming" : "?";
  std::printf("  IP address : %s\n", fmt_ip(r.from).c_str());
  std::printf("  MAC        : %s\n", fmt_mac(r.mac).c_str());
  std::printf("  Radio      : %s (id 0x%02x), board id %u\n",
              r.radio_id == kRadioIdHermesLite ? "Hermes-Lite" : "not a Hermes-Lite", r.radio_id,
              r.board_id);
  std::printf("  Gateware   : %u.%u%s\n", r.gw_major, r.gw_minor,
              r.gw_minor < 200 ? "" : (r.caps & 1) ? " (kiwi-offload, receive and transmit)"
                                                   : " (kiwi-offload, receive only)");
  std::printf("  Receivers  : %u\n", r.receivers);
  std::printf("  State      : %s\n", state);
  if (r.has_diag) {
    const auto& d = r.diag;
    std::printf("  Since the gateware started (15 = 15 or more): Ethernet PLL lock lost %u, AD9866 PLL lock lost %u,\n"
                "               Ethernet speed changes %u, link drops %u, TX gain writes waited %u,\n"
                "               AD9866 start-ups %u\n",
                d[0] >> 4, d[0] & 15, d[1] >> 4, d[1] & 15, d[2] >> 4, d[2] & 15);
    if (r.clk_count) {
      const double mhz = r.clk_count * 125.0 / 1048576.0;
      std::printf("  AD9866 clock: %.4f MHz against the Ethernet PHY's crystal (%+.0f ppm of 76.8 MHz;\n"
                  "               the crystals' own tolerances are some tens of ppm)\n", mhz, (mhz / 76.8 - 1) * 1e6);
    }
  }
}

bool confirm(const Options& o, const std::string& question) {
  if (o.yes) return true;
  if (!stdin_is_terminal()) {
    std::fflush(stdout);
    std::fprintf(stderr, "Not a terminal; pass --yes to confirm.\n");
    return false;
  }
  std::printf("%s [y/N] ", question.c_str());
  std::fflush(stdout);
  std::string line;
  if (!std::getline(std::cin, line)) return false;
  return !line.empty() && (line[0] == 'y' || line[0] == 'Y');
}

// File names are UTF-8 here, on Windows too (its manifest asks for that); left to itself std::filesystem takes them for
// something else there.
std::filesystem::path fs_path(const std::string& s) { return std::filesystem::u8path(s); }

// Check that a file name such as hl2b5up_cicrx.rbf or hl2b3to4_main.rbf suits the board.
// Returns an error message, or an empty string if it is fine.
std::string check_board(const std::string& path, uint8_t board_id) {
  const std::string base = fs_path(path).filename().u8string();
  size_t pos = base.find("hl2b");
  if (pos == std::string::npos || pos + 4 >= base.size() || !std::isdigit(static_cast<unsigned char>(base[pos + 4])))
    return "Can't tell from the file name (" + base + ") which HL2 board it is for.";
  size_t i = pos + 4;
  unsigned lo = 0;
  while (i < base.size() && std::isdigit(static_cast<unsigned char>(base[i])) && lo < 1000) lo = lo * 10 + (base[i++] - '0');
  unsigned hi = lo;
  if (base.compare(i, 2, "up") == 0) {
    hi = 63;
  } else if (base.compare(i, 2, "to") == 0 && i + 2 < base.size()) {
    i += 2;
    hi = 0;
    while (i < base.size() && std::isdigit(static_cast<unsigned char>(base[i])) && hi < 1000) hi = hi * 10 + (base[i++] - '0');
  }
  if (board_id < lo || board_id > hi)
    return "File " + base + " is for board " + std::to_string(lo) + (hi == lo ? "" : hi == 63 ? " and up" : "-" + std::to_string(hi)) +
           ", but this radio reports board id " + std::to_string(board_id) + ".";
  return "";
}

std::vector<uint8_t> read_rbf(const std::string& path) {
  std::error_code ec;
  if (!std::filesystem::is_regular_file(fs_path(path), ec)) throw std::runtime_error(path + " is not a regular file.");
  const auto size = std::filesystem::file_size(fs_path(path), ec);
  if (ec) throw std::runtime_error("Can't read the size of " + path + ": " + ec.message());
  if (size > kMaxImageSize)
    throw std::runtime_error(path + " is " + std::to_string(size) + " bytes; the update area holds at most " +
                             std::to_string(kMaxImageSize) + ".");
  std::ifstream f(fs_path(path), std::ios::binary);
  if (!f) throw std::runtime_error("Can't open " + path);
  std::vector<uint8_t> data((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
  if (f.bad() || data.size() != size) throw std::runtime_error("Error reading " + path);
  static const uint8_t tail[4] = {0x6a, 0xf7, 0xf7, 0xf7};
  bool ok = data.size() > 36;
  for (size_t i = 0; ok && i < 32; ++i) ok = data[i] == 0xff;
  if (ok) ok = std::memcmp(data.data() + 32, tail, 4) == 0;
  if (!ok) throw std::runtime_error(path + " doesn't look like a Cyclone IV .rbf file (unexpected header).");
  return data;
}

void progress(size_t done, size_t total) {
  const int width = 40;
  int filled = static_cast<int>(width * done / total);
  std::fprintf(stderr, "\r  [%.*s%*s] %3zu%%  %zu/%zu blocks", filled,
               "########################################", width - filled, "", 100 * done / total, done, total);
  std::fflush(stderr);
}

int cmd_info(Radio& radio) {
  Reply r = radio.discover_or_throw();
  std::printf("Hermes-Lite 2 at %s:\n", fmt_ip(radio.ip()).c_str());
  print_info(r);
  return 0;
}

int cmd_discover(const std::string& bcast_str) {
  in_addr bcast{};
  if (inet_pton(AF_INET, bcast_str.c_str(), &bcast) != 1) throw std::runtime_error("Bad broadcast address " + bcast_str);
  Udp udp;
  udp.broadcast(bcast, kPortMain, discovery_packet());
  int found = 0;
  const auto deadline = Clock::now() + milliseconds(1500);
  while (Clock::now() < deadline) {
    auto left = std::chrono::duration_cast<milliseconds>(deadline - Clock::now());
    auto r = udp.recv(std::nullopt, kPortMain, 0, left);
    if (!r) break;
    std::printf("%s:\n", found ? "\nFound" : "Found");
    print_info(*r);
    if (r->from.s_addr == htonl(INADDR_ANY)) std::printf("  (no IP address yet: still waiting for DHCP)\n");
    ++found;
  }
  if (!found) std::printf("No radios answered a broadcast to %s:1024.\n", bcast_str.c_str());
  return found ? 0 : 1;
}

void check_flashable(const Reply& r, const Options& o, const std::string& path) {
  if (r.type == kTypeRunning)
    throw std::runtime_error("The radio is streaming. Stop/close SparkSDR or any other SDR software and try again.");
  if (r.type != kTypeIdle) throw std::runtime_error("Unexpected reply type from the radio.");
  if (r.radio_id != kRadioIdHermesLite && !o.force)
    throw std::runtime_error("This radio doesn't identify as a Hermes-Lite. Use --force to flash anyway.");
  if (std::string err = check_board(path, r.board_id); !err.empty()) {
    if (!o.force) throw std::runtime_error(err + " Use --force to flash anyway.");
    std::printf("WARNING: %s Continuing because of --force.\n", err.c_str());
  }
}

int cmd_flash(Radio& radio, const Options& o, const std::string& path) {
  std::vector<uint8_t> image = read_rbf(path);
  const size_t blocks = (image.size() + kBlockSize - 1) / kBlockSize;

  Reply r = radio.discover_or_throw();
  std::printf("Hermes-Lite 2 at %s:\n", fmt_ip(radio.ip()).c_str());
  print_info(r);
  check_flashable(r, o, path);

  std::printf("\nFile: %s (%zu bytes, %zu blocks of 256)\n", path.c_str(), image.size(), blocks);
  if (!confirm(o, "Erase and reprogram the HL2 gateware?")) {
    std::printf("Aborted; nothing was changed.\n");
    return 1;
  }
  // The prompt may have waited a long time: make sure it's still the same idle radio.
  Reply now = radio.discover_or_throw();
  if (now.mac != r.mac) throw std::runtime_error("A different radio is answering at " + fmt_ip(radio.ip()) + " now. Nothing was changed.");
  check_flashable(now, o, path);

  auto& udp = radio.udp();
  std::printf("Erasing flash (this takes several seconds)...\n");
  std::vector<uint8_t> erase(kReplyLen, 0);
  erase[0] = 0xef, erase[1] = 0xfe, erase[2] = 0x03, erase[3] = 0x02;
  // An HL2 that isn't streaming sends its replies to whoever sent it the last datagram on port 1024
  // (network.v, from the UDP header alone): another host's discovery during the update would take the
  // erase's reply and the blocks' acknowledgements. 60 zero bytes take them back (the parser ignores them).
  const std::vector<uint8_t> claim(kReplyLen, 0);
  udp.drain();
  udp.send(radio.ip(), kPortMain, erase);
  for (const auto until = Clock::now() + seconds(30);;) {
    if (udp.recv(radio.ip(), kPortMain, kTypeRunning, milliseconds(20))) break;
    if (Clock::now() >= until)
      throw std::runtime_error(std::string(
          "No erase-complete reply from the radio. Power-cycle it, then run flash again; if the\n"
          "update area was erased it will start its factory gateware, which can be flashed too.\n") + kFactoryHint);
    udp.send(radio.ip(), kPortMain, claim);  // claimed back every 20 ms while it erases
  }

  std::printf("Programming:\n");
  std::fflush(stdout);
  std::vector<uint8_t> pkt(8 + kBlockSize);
  pkt[0] = 0xef, pkt[1] = 0xfe, pkt[2] = 0x03, pkt[3] = 0x01;
  pkt[4] = uint8_t(blocks >> 24), pkt[5] = uint8_t(blocks >> 16), pkt[6] = uint8_t(blocks >> 8), pkt[7] = uint8_t(blocks);
  const auto t0 = Clock::now();
  unsigned astray = 0;
  for (size_t b = 0; b < blocks; ++b) {
    const size_t off = b * kBlockSize;
    const size_t n = std::min(kBlockSize, image.size() - off);
    std::memcpy(pkt.data() + 8, image.data() + off, n);
    std::memset(pkt.data() + 8 + n, 0xff, kBlockSize - n);  // pad the last block with 0xFF
    // No retries: blocks carry no sequence number, so a resend after a lost ack would
    // write the same block twice. Once programming has started the gateware only accepts
    // more blocks (not a new erase) until it restarts, so a failure needs a power-cycle.
    // An acknowledgement that doesn't come, even after claiming the replies back, went to
    // another host: the block was taken, so the next one goes (up to kMaxAstray of them).
    bool acked = false;
    std::string why;
    try {
      udp.drain();
      udp.send(radio.ip(), kPortMain, pkt);
      acked = udp.recv(radio.ip(), kPortMain, kTypeSendMore, milliseconds(250)).has_value();
      if (!acked) {
        udp.send(radio.ip(), kPortMain, claim);
        acked = udp.recv(radio.ip(), kPortMain, kTypeSendMore, milliseconds(250)).has_value();
      }
      if (!acked && ++astray <= kMaxAstray) acked = true;
      if (!acked) why = "no acknowledgement for " + std::to_string(astray) + " blocks";
    } catch (const std::exception& e) {
      why = e.what();
    }
    if (!acked) {
      std::fprintf(stderr, "\n");
      throw std::runtime_error(
          "Programming stopped at block " + std::to_string(b + 1) + "/" + std::to_string(blocks) + " (" + why + ").\n"
          "The radio is now waiting for the rest of the image and won't accept a new update.\n"
          "Power-cycle it: the incomplete image fails its check and the HL2 starts its factory\n"
          "gateware. Then run flash again.\n" + kFactoryHint);
    }
    if (b % 16 == 0 || b + 1 == blocks) progress(b + 1, blocks);
  }
  const double secs = std::chrono::duration<double>(Clock::now() - t0).count();
  std::fprintf(stderr, "\n");
  std::printf("Programmed %zu blocks in %.1f s. Waiting for the HL2 to restart with the new gateware...\n", blocks, secs);
  if (astray > 0)
    std::printf("NOTE: %u acknowledgement%s went to another host (something else on the network talked to the\n"
                "radio during the update): it went on without them, and the radio checks the image itself as\n"
                "it starts (a bad one starts its factory gateware instead).\n", astray, astray == 1 ? "" : "s");

  const auto mac = r.mac;
  auto [status, nr] = radio.wait_for_restart([&](const Reply& x) { return x.mac == mac; }, seconds(20), seconds(60));
  if (status == Restart::kNeverWentDown) {
    std::printf("The radio is still running the old gateware. Power-cycle it to start the new one.\n");
    return 1;
  }
  if (status == Restart::kNotBack) {
    std::printf("The radio restarted but hasn't answered within a minute. Wait a little, then run\n"
                "`hl2tool discover`. If the new image were bad the HL2 would start its factory gateware.\n%s\n",
                kFactoryHint);
    return 1;
  }
  std::printf("Back up:\n");
  print_info(*nr);
  if (nr->from.s_addr != radio.ip().s_addr) std::printf("NOTE: the radio's IP address is now %s.\n", fmt_ip(nr->from).c_str());
  return 0;
}

// Parse "xx:yy" or a full "00:1c:c0:a2:xx:yy" (':' or '-' separators).
std::array<uint8_t, 2> parse_mac_tail(const std::string& s) {
  const std::string bad = "Bad MAC address '" + s + "'. Use xx:yy or 00:1c:c0:a2:xx:yy.";
  std::vector<unsigned> parts;
  size_t i = 0;
  for (;;) {
    size_t j = s.find_first_of(":-", i);
    std::string part = s.substr(i, j == std::string::npos ? std::string::npos : j - i);
    if (part.empty() || part.size() > 2 || part.find_first_not_of("0123456789abcdefABCDEF") != std::string::npos)
      throw std::runtime_error(bad);
    parts.push_back(std::stoul(part, nullptr, 16));
    if (j == std::string::npos) break;
    i = j + 1;
  }
  if (parts.size() == 6) {
    for (int k = 0; k < 4; ++k)
      if (parts[k] != kMacPrefix[k])
        throw std::runtime_error("The HL2 only lets you change the last two bytes of its MAC; the first four are always 00:1c:c0:a2.");
    return {uint8_t(parts[4]), uint8_t(parts[5])};
  }
  if (parts.size() == 2) return {uint8_t(parts[0]), uint8_t(parts[1])};
  throw std::runtime_error(bad);
}

std::array<uint8_t, 4> parse_static_ip(const std::string& s) {
  in_addr a{};
  if (inet_pton(AF_INET, s.c_str(), &a) != 1) throw std::runtime_error("Bad IP address '" + s + "'.");
  std::array<uint8_t, 4> b;
  std::memcpy(b.data(), &a.s_addr, 4);  // network byte order: b[0] is the first octet
  if (b[0] == 0 || b[0] == 127 || b[0] >= 224 || (b[0] == 169 && b[1] == 254))
    throw std::runtime_error(s + " can't be used as the radio's address (zero, loopback, link-local, multicast or reserved).");
  return b;
}

// Restart the radio and wait for a reply that `match` accepts.
std::optional<Reply> reboot_and_find(Radio& radio, const std::function<bool(const Reply&)>& match) {
  std::printf("Restarting the HL2...\n");
  std::fflush(stdout);
  radio.reboot();
  auto [status, r] = radio.wait_for_restart(match, seconds(10), seconds(45));
  if (status == Restart::kNeverWentDown) {
    std::printf("The radio kept answering, so it didn't restart (its gateware may not support a remote\n"
                "restart). Power-cycle it instead.\n");
    return std::nullopt;
  }
  if (status == Restart::kNotBack) {
    std::printf("The radio restarted but hasn't answered yet. If its IP changed, find it with\n"
                "`hl2tool discover`.\n");
    return std::nullopt;
  }
  std::printf("Back up:\n");
  print_info(*r);
  if (r->from.s_addr != radio.ip().s_addr)
    std::printf("NOTE: the radio's IP address is now %s; use `-i %s` from now on.\n", fmt_ip(r->from).c_str(),
                fmt_ip(r->from).c_str());
  return r;
}

void print_settings(const char* label, uint8_t cfg, uint8_t hi, uint8_t lo, const uint8_t ip[4]) {
  std::printf("%s\n", label);
  std::printf("  Alternate MAC : %s (%s)\n", fmt_mac(hl2_mac(hi, lo)).c_str(), cfg & kCfgAltMac ? "enabled" : "disabled");
  const char* mode = !(cfg & kCfgStaticIp) ? "disabled: DHCP, else 169.254.x.x"
                     : cfg & kCfgDhcpFirst ? "enabled: DHCP first, this address if DHCP fails"
                                           : "enabled: always this address";
  std::printf("  Static IP     : %s (%s)\n", fmt_ip(ip).c_str(), mode);
}

const char* kNoReadback =
    "This gateware doesn't answer EEPROM reads on UDP port 1025 (it was built without the\n"
    "extended responder), so writes can't be read back now. They are checked from the\n"
    "discovery reply after the radio restarts.\n";

int cmd_config_show(Radio& radio) {
  Reply r = radio.discover_or_throw();
  std::printf("Hermes-Lite 2 at %s, gateware %u.%u\n", fmt_ip(radio.ip()).c_str(), r.gw_major, r.gw_minor);
  std::printf("MAC in use now: %s\n\n", fmt_mac(r.mac).c_str());
  print_settings("EEPROM settings loaded at power-up:", r.eeprom_cfg, r.alt_mac[0], r.alt_mac[1], r.static_ip.data());

  auto cfg = radio.try_eeprom_read(kRegConfig);
  if (!cfg) {
    std::printf("\n%s", kNoReadback);
    return 0;
  }
  const uint8_t hi = radio.eeprom_read(kRegMacHi), lo = radio.eeprom_read(kRegMacLo);
  uint8_t ip[4];
  for (int k = 0; k < 4; ++k) ip[k] = radio.eeprom_read(uint8_t(kRegStaticIp0 + k));
  std::printf("\n");
  print_settings("Stored in the EEPROM now:", *cfg, hi, lo, ip);
  if ((*cfg & kCfgReported) != (r.eeprom_cfg & kCfgReported) || hi != r.alt_mac[0] || lo != r.alt_mac[1] ||
      std::memcmp(ip, r.static_ip.data(), 4) != 0)
    std::printf("The stored settings differ from the ones loaded at power-up; they take effect at the next restart.\n");
  return 0;
}

// The current config byte: read live if the gateware answers, else rebuilt from the bits
// reported at power-up (bits 4:0 aren't reported, but the gateware doesn't use them).
struct Config {
  uint8_t value;
  bool live;
};

Config read_config(Radio& radio, const Reply& r) {
  if (auto c = radio.try_eeprom_read(kRegConfig)) return {*c, true};
  std::printf("%s", kNoReadback);
  return {uint8_t(r.eeprom_cfg & kCfgReported), false};
}

// Write EEPROM registers, verify them, and optionally restart and check the result.
// `match` recognises the radio after the restart; `check` returns an error or "".
int apply_eeprom(Radio& radio, const Options& o, const Reply& before, const std::vector<std::pair<uint8_t, uint8_t>>& writes,
                 bool live, const std::function<bool(const Reply&)>& match,
                 const std::function<std::string(const Reply&)>& check) {
  if (o.reboot && before.type == kTypeRunning)
    throw std::runtime_error("The radio is streaming, so --reboot can't restart it. Stop the SDR software first,\n"
                             "or leave out --reboot and power-cycle it later. Nothing was changed.");
  if (!confirm(o, "Write to the EEPROM?")) {
    std::printf("Aborted; nothing was changed.\n");
    return 1;
  }
  if (live) {
    for (auto [reg, v] : writes) radio.eeprom_write(reg, v);
    for (auto [reg, v] : writes) {
      const uint8_t got = radio.eeprom_read(reg);
      if (got != v) {
        char msg[128];
        std::snprintf(msg, sizeof msg, "EEPROM read-back of register 0x%02x gave 0x%02x, expected 0x%02x. Try again.", reg, got, v);
        throw std::runtime_error(msg);
      }
    }
    std::printf("Stored and verified.\n");
  } else {
    for (auto [reg, v] : writes) radio.eeprom_write_blind(reg, v);
    std::printf("Sent (no read-back possible on this gateware).\n");
  }

  if (!o.reboot) {
    std::printf("The change takes effect when the HL2 restarts: power-cycle it or run `hl2tool reboot`%s.\n",
                live ? "" : ", then check it with `hl2tool config`");
    return 0;
  }
  auto r = reboot_and_find(radio, match);
  if (!r) return 1;
  if (std::string err = check(*r); !err.empty()) {
    std::printf("ERROR: %s\n", err.c_str());
    return 1;
  }
  std::printf("The new settings are in effect.\n");
  return 0;
}

int cmd_mac_set(Radio& radio, const Options& o, const std::string& value) {
  const auto tail = parse_mac_tail(value);
  const auto new_mac = hl2_mac(tail[0], tail[1]);
  Reply r = radio.discover_or_throw();
  std::printf("Hermes-Lite 2 at %s, gateware %u.%u, MAC in use now %s\n", fmt_ip(radio.ip()).c_str(), r.gw_major,
              r.gw_minor, fmt_mac(r.mac).c_str());
  const Config cfg = read_config(radio, r);

  std::vector<std::pair<uint8_t, uint8_t>> writes = {{kRegMacHi, tail[0]}, {kRegMacLo, tail[1]}};
  if (!(cfg.value & kCfgAltMac)) writes.push_back({kRegConfig, uint8_t(cfg.value | kCfgAltMac)});
  std::printf("Will store MAC %s in the EEPROM%s.\n", fmt_mac(new_mac).c_str(),
              cfg.value & kCfgAltMac ? " (alternate MAC is already enabled)" : " and enable it");
  std::printf("If your DHCP server hands out addresses by MAC, the radio's IP may change after the restart.\n");
  return apply_eeprom(
      radio, o, r, writes, cfg.live, [&](const Reply& x) { return x.mac == new_mac; },
      [&](const Reply& x) { return x.mac == new_mac ? "" : "the radio came back with MAC " + fmt_mac(x.mac); });
}

int cmd_mac_disable(Radio& radio, const Options& o) {
  Reply r = radio.discover_or_throw();
  const Config cfg = read_config(radio, r);
  if (!(cfg.value & kCfgAltMac)) {
    std::printf("The alternate MAC is already disabled. Nothing to do.\n");
    return 0;
  }
  // Default MAC is 00:1c:c0:a2:13:dd, or 13:df with some IO boards (hermeslite_core.v).
  const auto def1 = hl2_mac(0x13, 0xdd), def2 = hl2_mac(0x13, 0xdf);
  std::printf("Will disable the alternate MAC; the HL2 goes back to its default MAC (%s).\n", fmt_mac(def1).c_str());
  std::printf("If your DHCP server hands out addresses by MAC, the radio's IP may change after the restart.\n");
  return apply_eeprom(
      radio, o, r, {{kRegConfig, uint8_t(cfg.value & ~kCfgAltMac)}}, cfg.live,
      [&](const Reply& x) { return x.mac == def1 || x.mac == def2; }, [](const Reply&) { return std::string(); });
}

int cmd_ip_set(Radio& radio, const Options& o, const std::string& value) {
  const auto ip = parse_static_ip(value);
  Reply r = radio.discover_or_throw();
  std::printf("Hermes-Lite 2 at %s, gateware %u.%u, MAC %s\n", fmt_ip(radio.ip()).c_str(), r.gw_major, r.gw_minor,
              fmt_mac(r.mac).c_str());
  const Config cfg = read_config(radio, r);

  const uint8_t new_cfg = uint8_t((cfg.value | kCfgStaticIp) & ~kCfgDhcpFirst) | (o.dhcp_first ? kCfgDhcpFirst : 0);
  std::vector<std::pair<uint8_t, uint8_t>> writes;
  for (int k = 0; k < 4; ++k) writes.push_back({uint8_t(kRegStaticIp0 + k), ip[k]});
  if (new_cfg != cfg.value) writes.push_back({kRegConfig, new_cfg});
  std::printf("Will store static IP %s in the EEPROM (%s).\n", fmt_ip(ip.data()).c_str(),
              o.dhcp_first ? "used only if DHCP fails for 15 s" : "always used, no DHCP");
  std::printf("The HL2 has no netmask or gateway setting: pick an address on this computer's subnet\n"
              "that your DHCP server won't hand out.\n");
  const auto mac = r.mac;
  return apply_eeprom(
      radio, o, r, writes, cfg.live, [&](const Reply& x) { return x.mac == mac; },
      [&](const Reply& x) -> std::string {
        if (o.dhcp_first || std::memcmp(&x.from.s_addr, ip.data(), 4) == 0) return "";
        return "the radio came back at " + fmt_ip(x.from) + ", not " + fmt_ip(ip.data());
      });
}

int cmd_ip_disable(Radio& radio, const Options& o) {
  Reply r = radio.discover_or_throw();
  const Config cfg = read_config(radio, r);
  if (!(cfg.value & kCfgStaticIp)) {
    std::printf("The static IP is already disabled. Nothing to do.\n");
    return 0;
  }
  std::printf("Will disable and clear the static IP; the HL2 goes back to DHCP (169.254.x.x if there's\n"
              "no DHCP server).\n");
  const auto mac = r.mac;
  // Disable first, then zero the stored address (as on a new radio).
  std::vector<std::pair<uint8_t, uint8_t>> writes = {{kRegConfig, uint8_t(cfg.value & ~(kCfgStaticIp | kCfgDhcpFirst))}};
  for (int k = 0; k < 4; ++k) writes.push_back({uint8_t(kRegStaticIp0 + k), 0});
  return apply_eeprom(
      radio, o, r, writes, cfg.live, [&](const Reply& x) { return x.mac == mac; },
      [](const Reply&) { return std::string(); });
}

int cmd_reboot(Radio& radio) {
  Reply r = radio.discover_or_throw();
  if (r.type == kTypeRunning)
    throw std::runtime_error("The radio is streaming, so it can't be restarted remotely. Stop the SDR software first.");
  const auto mac = r.mac;
  const in_addr ip = radio.ip();
  // Match the same IP too, in case a stored MAC change takes effect with this restart.
  return reboot_and_find(radio, [&](const Reply& x) { return x.mac == mac || x.from.s_addr == ip.s_addr; }) ? 0 : 1;
}

// ---------------------------------------------------------------------------------------- --latest

constexpr const char* kReleaseRepo = "madpsy/hermeslite2";
constexpr const char* kDefaultImage = "hl2b5up_ko.rbf";
constexpr const char* kTxImage = "hl2b5up_kotx.rbf";

// SHA-256 (FIPS 180-4), for checking a downloaded image against the release's SHA256SUMS.
std::string sha256_hex(const std::vector<uint8_t>& data) {
  static const uint32_t k[64] = {
      0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
      0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
      0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
      0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
      0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
      0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
      0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
      0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};
  uint32_t h[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
  auto rotr = [](uint32_t x, int n) { return (x >> n) | (x << (32 - n)); };
  std::vector<uint8_t> m(data);
  const uint64_t bits = uint64_t(data.size()) * 8;
  m.push_back(0x80);
  while (m.size() % 64 != 56) m.push_back(0);
  for (int i = 7; i >= 0; --i) m.push_back(uint8_t(bits >> (8 * i)));
  for (size_t off = 0; off < m.size(); off += 64) {
    uint32_t w[64];
    for (int i = 0; i < 16; ++i)
      w[i] = uint32_t(m[off + 4 * i]) << 24 | uint32_t(m[off + 4 * i + 1]) << 16 | uint32_t(m[off + 4 * i + 2]) << 8 |
             m[off + 4 * i + 3];
    for (int i = 16; i < 64; ++i) {
      const uint32_t s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >> 3);
      const uint32_t s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >> 10);
      w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    uint32_t a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], hh = h[7];
    for (int i = 0; i < 64; ++i) {
      const uint32_t t1 = hh + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + k[i] + w[i];
      const uint32_t t2 = (rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
      hh = g, g = f, f = e, e = d + t1, d = c, c = b, b = a, a = t1 + t2;
    }
    h[0] += a, h[1] += b, h[2] += c, h[3] += d, h[4] += e, h[5] += f, h[6] += g, h[7] += hh;
  }
  char out[65];
  for (int i = 0; i < 8; ++i) std::snprintf(out + 8 * i, 9, "%08x", h[i]);
  return std::string(out, 64);
}

// Run a program (no shell, so nothing in the arguments is interpreted) and return its exit
// status; its standard output is collected in *out when out is given.
#ifdef _WIN32
// One argument as Windows programs split a command line (CommandLineToArgvW's rules).
std::string quoted(const std::string& a) {
  std::string q = "\"";
  size_t slashes = 0;
  for (char c : a) {
    if (c == '\\') {
      ++slashes;
      continue;
    }
    q.append(c == '"' ? 2 * slashes + 1 : slashes, '\\');
    slashes = 0;
    q += c;
  }
  q.append(2 * slashes, '\\');
  return q + '"';
}

int run(const std::vector<std::string>& argv, std::string* out = nullptr) {
  // Windows' own copy (Windows 10 1803 on), by its full path: never one that lies in the current folder.
  char sys[MAX_PATH];
  const UINT sn = GetSystemDirectoryA(sys, sizeof sys);
  if (sn == 0 || sn >= sizeof sys) throw std::runtime_error("Can't find the Windows system folder.");
  const std::string exe = std::string(sys, sn) + "\\" + argv[0] + ".exe";
  std::string line;
  for (const auto& a : argv) line += (line.empty() ? "" : " ") + quoted(a);

  HANDLE rd = nullptr, wr = nullptr;
  STARTUPINFOA si{};
  si.cb = sizeof si;
  if (out) {
    SECURITY_ATTRIBUTES sa{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
    if (!CreatePipe(&rd, &wr, &sa, 0)) throw std::runtime_error("CreatePipe: " + win_error(GetLastError()));
    SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = wr;
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
  }
  PROCESS_INFORMATION pi{};
  const BOOL ok = CreateProcessA(exe.c_str(), line.data(), nullptr, nullptr, out != nullptr, 0, nullptr, nullptr, &si, &pi);
  const DWORD err = ok ? 0 : GetLastError();
  if (wr) CloseHandle(wr);
  if (!ok) {
    if (rd) CloseHandle(rd);
    if (err == ERROR_FILE_NOT_FOUND) throw std::runtime_error(exe + " not found: it is needed to download from GitHub (Windows 10 or later has it).");
    throw std::runtime_error("Can't run " + exe + ": " + win_error(err));
  }
  if (out) {
    char buf[4096];
    DWORD n = 0;
    while (ReadFile(rd, buf, sizeof buf, &n, nullptr) && n > 0) out->append(buf, n);
    CloseHandle(rd);
  }
  WaitForSingleObject(pi.hProcess, INFINITE);
  DWORD status = 128;
  GetExitCodeProcess(pi.hProcess, &status);
  CloseHandle(pi.hThread);
  CloseHandle(pi.hProcess);
  return int(status);
}
#else
int run(const std::vector<std::string>& argv, std::string* out = nullptr) {
  std::vector<char*> args;
  for (const auto& a : argv) args.push_back(const_cast<char*>(a.c_str()));
  args.push_back(nullptr);
  int fds[2] = {-1, -1};
  posix_spawn_file_actions_t fa;
  posix_spawn_file_actions_init(&fa);
  if (out) {
    if (pipe(fds) != 0) throw std::runtime_error("pipe() failed");
    posix_spawn_file_actions_adddup2(&fa, fds[1], STDOUT_FILENO);
    posix_spawn_file_actions_addclose(&fa, fds[0]);
    posix_spawn_file_actions_addclose(&fa, fds[1]);
  }
  pid_t pid = 0;
  const int err = posix_spawnp(&pid, args[0], &fa, nullptr, args.data(), environ);
  posix_spawn_file_actions_destroy(&fa);
  if (out) close(fds[1]);
  if (err != 0) {
    if (out) close(fds[0]);
    if (err == ENOENT) throw std::runtime_error(argv[0] + " not found: it is needed to download from GitHub.");
    throw std::runtime_error("Can't run " + argv[0] + ": " + std::strerror(err));
  }
  if (out) {
    char buf[4096];
    ssize_t n;
    while ((n = read(fds[0], buf, sizeof buf)) > 0 || (n < 0 && errno == EINTR))
      if (n > 0) out->append(buf, size_t(n));
    close(fds[0]);
  }
  int status = 0;
  while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {
  }
  return WIFEXITED(status) ? WEXITSTATUS(status) : 128;
}
#endif

// A temporary directory, removed with everything in it when this goes out of scope.
struct TempDir {
  std::string path;
  TempDir() {
#ifdef _WIN32
    // (the user's own temporary folder: no other user can get into it)
    std::random_device rnd;
    for (int i = 0; i < 16; ++i) {
      char name[32];
      std::snprintf(name, sizeof name, "hl2tool.%08x%08x", unsigned(rnd()), unsigned(rnd()));
      const auto p = std::filesystem::temp_directory_path() / name;
      if (!std::filesystem::create_directory(p)) continue;  // there already
      path = p.u8string();
      return;
    }
    throw std::runtime_error("Can't create a temporary folder.");
#else
    std::string tmpl = (std::filesystem::temp_directory_path() / "hl2tool.XXXXXX").string();
    if (!mkdtemp(tmpl.data())) throw std::runtime_error("Can't create a temporary directory: " + std::string(std::strerror(errno)));
    path = tmpl;
#endif
  }
  ~TempDir() {
    std::error_code ec;
    std::filesystem::remove_all(fs_path(path), ec);
  }
  TempDir(const TempDir&) = delete;
  TempDir& operator=(const TempDir&) = delete;
};

// "ko", "kotx" and "cicrx" are short for the images a release carries; anything else must be the
// name of a .rbf asset.
std::string release_image_name(const std::string& what) {
  if (what.empty() || what == "ko") return kDefaultImage;
  if (what == "kotx") return kTxImage;
  if (what == "cicrx") return "hl2b5up_cicrx.rbf";
  bool ok = what.size() > 4 && what.compare(what.size() - 4, 4, ".rbf") == 0;
  for (char c : what) ok = ok && (std::isalnum(static_cast<unsigned char>(c)) || c == '_' || c == '-' || c == '.');
  if (!ok) throw std::runtime_error("\"" + what + "\" is not a gateware image name (ko, kotx, cicrx or NAME.rbf).");
  return what;
}

// Download a gateware image from the newest release into dir, check it against the release's
// SHA256SUMS, and return its path. The file keeps its own name, which the board check reads.
std::string download_latest(const std::string& image, const TempDir& dir) {
  const std::string base = std::string("https://github.com/") + kReleaseRepo + "/releases";
  // releases/latest redirects to the newest versioned release: use that tag, so the files
  // come from one release and it can be named. If it can't be resolved, the moving "latest"
  // release has the same files.
  std::string tag = "latest", redirect;
  if (run({"curl", "-sS", "--proto", "=https", "--max-time", "30", "-o", kNullDevice, "-w", "%{redirect_url}",
           base + "/latest"},
          &redirect) == 0) {
    const auto at = redirect.rfind("/tag/");
    if (at != std::string::npos && at + 5 < redirect.size()) tag = redirect.substr(at + 5);
  }
  for (char c : tag)
    if (!(std::isalnum(static_cast<unsigned char>(c)) || c == '.' || c == '-' || c == '_')) tag = "latest";
  std::printf("Downloading %s from %s release %s...\n", image.c_str(), kReleaseRepo, tag.c_str());
  std::fflush(stdout);

  auto fetch = [&](const std::string& name) {
    const std::string to = dir.path + kSeparator + name;
    if (run({"curl", "-fsSL", "--proto", "=https", "--retry", "2", "--max-time", "300", "-o", to,
             base + "/download/" + tag + "/" + name}) != 0)
      throw std::runtime_error("Couldn't download " + name + " from " + base + "/tag/" + tag +
                               ". Check the name (ko, kotx, cicrx or an .rbf the release has) and the network.");
    return to;
  };
  const std::string sums_path = fetch("SHA256SUMS");
  const std::string path = fetch(image);

  std::string want;
  std::ifstream sums(fs_path(sums_path));
  for (std::string line; std::getline(sums, line);) {
    // "<64 hex>  <name>" (sha256sum / shasum; a '*' marks binary mode)
    if (line.size() < 66) continue;
    std::string name = line.substr(64);
    name.erase(0, name.find_first_not_of(" *"));
    while (!name.empty() && (name.back() == '\r' || name.back() == ' ')) name.pop_back();
    if (name == image) want = line.substr(0, 64);
  }
  if (want.empty()) throw std::runtime_error("The release's SHA256SUMS has no entry for " + image + ": not flashing it.");
  std::ifstream f(fs_path(path), std::ios::binary);
  std::vector<uint8_t> data((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
  const std::string got = sha256_hex(data);
  if (got != want)
    throw std::runtime_error("The downloaded " + image + " doesn't match the release's SHA256SUMS (got " + got +
                             ", expected " + want + "): not flashing it.");
  std::printf("SHA-256 %s matches the release's SHA256SUMS.\n", got.c_str());
  return path;
}

void usage() {
  std::printf(
      "hl2tool - flash Hermes-Lite 2 gateware and set its MAC/IP over the network\n"
      "\n"
      "Usage: hl2tool [options] <command> [args]\n"
      "\n"
      "Commands:\n"
      "  info                    Show the radio's details (default command)\n"
      "  discover [BCAST]        Find radios by broadcast (default 255.255.255.255)\n"
      "  flash FILE.rbf          Erase and program new gateware, then wait for the restart\n"
      "  flash --latest [IMAGE]  The same with an image from the newest GitHub release, checked\n"
      "                          against its SHA256SUMS: ko (kiwi-offload, the default), kotx\n"
      "                          (kiwi-offload with transmit), cicrx (stock 74.2) or NAME.rbf.\n"
      "                          Needs curl.\n"
      "  config                  Show the MAC/IP settings (also: `mac`, `ip`)\n"
      "  mac set XX:YY           Use MAC 00:1c:c0:a2:XX:YY (a full MAC is accepted too)\n"
      "  mac disable             Go back to the default MAC\n"
      "  ip set A.B.C.D          Use a fixed IP address (add --dhcp-first to use it only\n"
      "                          when DHCP fails)\n"
      "  ip disable              Go back to DHCP\n"
      "  reboot                  Restart the radio (only when it isn't streaming)\n"
      "\n"
      "MAC/IP changes are stored in the radio's EEPROM and take effect at the next restart.\n"
      "\n"
      "Options:\n"
      "  -i, --ip ADDR           Radio IP address (default %s)\n"
      "  -y, --yes               Don't ask for confirmation\n"
      "      --force             Flash even if the file name doesn't match the board\n"
      "      --latest            With `flash`: download the image from the newest release\n"
      "      --reboot            After a MAC/IP change, restart the radio and check it\n"
      "      --dhcp-first        With `ip set`: try DHCP first, use the fixed IP as fallback\n"
      "  -h, --help              Show this help\n"
      "      --version           Show the version\n",
      kDefaultIp);
}

}  // namespace

int main(int argc, char** argv) {
  Options o;
  std::vector<std::string> args;
  for (int i = 1; i < argc; ++i) {
    std::string a = argv[i];
    if (a == "-h" || a == "--help") {
      usage();
      return 0;
    } else if (a == "--version") {
      std::printf("hl2tool %s\n", HL2_VERSION);
      return 0;
    } else if (a == "-i" || a == "--ip") {
      if (++i >= argc) {
        std::fprintf(stderr, "%s needs an address\n", a.c_str());
        return 2;
      }
      o.ip_str = argv[i];
    } else if (a == "-y" || a == "--yes") {
      o.yes = true;
    } else if (a == "--force") {
      o.force = true;
    } else if (a == "--reboot") {
      o.reboot = true;
    } else if (a == "--dhcp-first") {
      o.dhcp_first = true;
    } else if (a == "--latest") {
      o.latest = true;
    } else if (a.size() > 1 && a[0] == '-') {
      std::fprintf(stderr, "Unknown option %s (see --help)\n", a.c_str());
      return 2;
    } else {
      args.push_back(a);
    }
  }
  if (inet_pton(AF_INET, o.ip_str.c_str(), &o.ip) != 1) {
    std::fprintf(stderr, "Bad IP address %s\n", o.ip_str.c_str());
    return 2;
  }
  if (args.empty()) args.push_back("info");

  try {
    [[maybe_unused]] const NetStart net;
    const std::string& cmd = args[0];
    const size_t n = args.size();
    if (cmd == "discover" && n <= 2) return cmd_discover(n == 2 ? args[1] : "255.255.255.255");

    Radio radio(o.ip);
    if (cmd == "info" && n == 1) return cmd_info(radio);
    if (cmd == "flash" && o.latest && n <= 2) {
      const std::string image = release_image_name(n == 2 ? args[1] : "");
      TempDir dir;
      return cmd_flash(radio, o, download_latest(image, dir));
    }
    if (cmd == "flash" && n == 2) return cmd_flash(radio, o, args[1]);
    if ((cmd == "config" || cmd == "mac" || cmd == "ip") && n == 1) return cmd_config_show(radio);
    if (cmd == "mac" && n == 3 && args[1] == "set") return cmd_mac_set(radio, o, args[2]);
    if (cmd == "mac" && n == 2 && args[1] == "disable") return cmd_mac_disable(radio, o);
    if (cmd == "ip" && n == 3 && args[1] == "set") return cmd_ip_set(radio, o, args[2]);
    if (cmd == "ip" && n == 2 && args[1] == "disable") return cmd_ip_disable(radio, o);
    if (cmd == "reboot" && n == 1) return cmd_reboot(radio);
    std::fprintf(stderr, "Unknown or incomplete command (see --help)\n");
    return 2;
  } catch (const std::exception& e) {
    std::fflush(stdout);
    std::fprintf(stderr, "ERROR: %s\n", e.what());
    return 1;
  }
}
