// ko_tx: the transmitter, in the ADC clock domain (76.8 MHz): bursts, sequencing, safety and the DSP chain.
//
// Chain (stock rates and arithmetic): 48 kHz {I, Q} -> ko_firint (stock FirInterp8_1024, x8) -> ko_cicint (stock
// CicInterpM5, x200, GBITS 31) -> ko_mixtx (the stock CORDIC's output at the stock gain) -> 12-bit DAC.
// Samples come from the TX ring (ko_txring) at the reader position; each one read is zeroed behind it.
//
// Bursts (gateware/tx/protocol.md): ko_txin posts START / END through mailboxes; one burst plays (act), one more may
// wait behind it (pend). Key-down: TX OC code + TX LNA gain (oc_tx, tx_en) -> relay settle -> T/R (tr) -> rf_delay
// after the first step -> RF: the first sample. Scheduled bursts: the chain restarts D_ALIGN clocks early so that the
// FIR takes the first sample at the start tick exactly. Key-up: the last sample, then the hold, T/R off,
// ptt_out_delay, RX code and LNA gain back.
// A ramp (256 samples, 5.3 ms) ends a burst that cannot finish normally: abort, TX no longer allowed, the watchdog,
// the key-down limit, over-temperature, the TX inhibit input, reflected power over the trip.
// An underrun (the ring empty before the burst's end: the host held up) doesn't end it: the last sample is held and
// faded out (the same 256-sample ramp; a CW burst's key goes up), keyed still, and the samples fade back in when
// they come, from where the reader stopped (the host moves its timeline by the time the ring was empty). Fault bit 0
// records it. Empty for STARVE_MS (a host whose sending stopped while its keepalives go on, which the watchdog
// doesn't see) ends the burst with the ramp, as an underrun did before.
//
// CW (as stock radio.v): an envelope goes straight into the mixer (the FIR and CIC bypassed), I only; its position
// `lev` rises and falls 1 per clock to 0x4d800 (4.13 ms ramps), its level is a raised cosine of it (stock: linear,
// lev[18:4], still selectable), full scale at the DAC at the top. Two sources:
//   - CW bursts (format 1): each sample's key bit (u32 bit 0) is taken at the sample's FIR take, at start + 1600 k;
//   - the key jack (0x34 [2]): tip = key, ring = PTT, stock's CWTX / CWHANG timing with the element delay D = the
//     rf_delay (stock: the TX buffer latency; 0 while PTT is held), the hang from 0x10; our sequencing first.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

(* multstyle = "dsp" *)
module ko_tx #(
    // measured in simulation: the first FIR take is at the start tick; a step's half-way point
    // leaves the DAC 104,870 clocks later (the latency L); a full-scale sample's first effect at the DAC is 36,995
    // clocks after its take, its last 161,443 (key-on / key-off are reported with margin: 30,000, 168,000)
    parameter [15:0] D_ALIGN = 16'd1742,    // the chain restart's lead on the start tick
    parameter [31:0] L_ON    = 32'd30000,   // key-on tick = the first nonzero FIR take + L_ON
    parameter [31:0] L_OFF   = 32'd168000,  // key-off tick = the last nonzero FIR take + L_OFF
    parameter [7:0]  L_CWOFF = 8'd64,       // CW: key-on = the envelope's first nonzero clock, key-off its last + this
    parameter [7:0]  STARVE_MS = 8'd200,    // an underrun rides through this long, then ends the burst
    parameter [16:0] MS_CLKS = 17'd76800    // clocks a millisecond (simulations shorten it)
) (
    input  wire        clk,
    input  wire [47:0] ticks,
    input  wire  [5:0] cmd_addr,
    input  wire [31:0] cmd_data,
    input  wire        cmd_rqst,
    // from ko_txin (Ethernet receive clock): fields held, then a toggle
    input  wire        st_tgl,
    input  wire [15:0] st_burst,
    input  wire [15:0] st_pb,
    input  wire        st_sched,
    input  wire [47:0] st_tick,
    input  wire        st_fmt,
    input  wire        en_tgl,
    input  wire [15:0] en_burst,
    input  wire [15:0] en_pe,
    input  wire        en_abort,
    input  wire        hw_tgl,
    input  wire [15:0] hw_in,
    input  wire        pkt_tgl,
    input  wire        gap_tgl,
    input  wire        ovf_tgl,
    input  wire        late_tgl,
    // to ko_txin
    output reg  [15:0] rpos = 16'd0,
    output reg         rp_tgl = 1'b0,
    output reg         allowed = 1'b0,
    // ring port B
    output reg         rwe = 1'b0,
    output reg  [10:0] ra = 11'd0,
    input  wire [31:0] rq,
    // from other domains
    input  wire        temp_ok,
    input  wire        ck_tgl,             // ko_diag: the AD9866 PLL lost lock (a toggle, on the clock pin)
    input  wire        inhibit,
    input  wire        key_in,              // the key jack (debounced): tip, key
    input  wire        ring_in,             //                          ring, PTT
    input  wire [11:0] revpwr,              // (the control clock's: read when adc_tgl says a sweep is in)
    input  wire        adc_tgl,             // toggles with each slow-ADC sweep published
    // outputs
    output reg         tx_en = 1'b0,        // AD9866 TX (and its TX LNA gain)
    output reg         tr = 1'b0,           // T/R relay, PA (control's tx_on)
    output reg         oc_tx = 1'b0,        // OC pins: the TX code
    output wire        loopback,
    output reg         ptt_off = 1'b0,      // 0x34 [6]: the PTT output (pa_exttr) held off
    output wire  [3:0] ps_pair,             // PureSignal: the DDC pair whose mixers see the DAC (15: none)
    output reg         vna = 1'b0,          // VNA (0x09 [23], stock): DDC 0's NCO is the TX NCO
    output reg  [31:0] nco = 32'd0,         // the TX NCO's phase increment (0x33, or the VNA scan's)
    output reg         nco_rst = 1'b0,      // VNA: both NCOs' phases reset (a frequency change)
    output wire [11:0] dac,
    // HLS1 fields, held while ko_us reads them
    input  wire        lock,
    output reg         ack = 1'b0,
    output reg         hls_tgl = 1'b0,      // send an HLS1: a state change, a fault, every 100 ms while allowed
    output reg  [15:0] h_level = 16'd0,
    output reg   [7:0] h_state = 8'd0,
    output reg  [15:0] h_faults = 16'd0,
    output reg  [47:0] h_now = 48'd0,
    output reg  [47:0] h_kon = 48'd0,
    output reg  [47:0] h_koff = 48'd0,
    output reg   [7:0] h_in = 8'd0          // inputs: [0] key, [1] ring, [2] TX inhibit
);
    // ---------------------------------------------------------------- crossings
    reg [2:0] s_st = 0, s_en = 0, s_hw = 0, s_pk = 0, s_gp = 0, s_ov = 0, s_lt = 0, s_lk = 0;
    reg [1:0] s_tmp = 2'b11, s_inh = 2'b00, s_ky = 2'b00, s_rg = 2'b00;
    reg [2:0] s_ad = 3'd0;
    reg [2:0] s_ck = 3'd0;
    always @(posedge clk) begin
        s_st <= {s_st[1:0], st_tgl};  s_en <= {s_en[1:0], en_tgl};  s_hw <= {s_hw[1:0], hw_tgl};
        s_pk <= {s_pk[1:0], pkt_tgl}; s_gp <= {s_gp[1:0], gap_tgl}; s_ov <= {s_ov[1:0], ovf_tgl};
        s_lt <= {s_lt[1:0], late_tgl}; s_lk <= {s_lk[1:0], lock};
        s_tmp <= {s_tmp[0], temp_ok}; s_inh <= {s_inh[0], inhibit};
        s_ky <= {s_ky[0], key_in}; s_rg <= {s_rg[0], ring_in}; s_ad <= {s_ad[1:0], adc_tgl};
        s_ck <= {s_ck[1:0], ck_tgl};
    end
    wire e_st = s_st[2] ^ s_st[1], e_en = s_en[2] ^ s_en[1], e_hw = s_hw[2] ^ s_hw[1], e_pk = s_pk[2] ^ s_pk[1];
    wire e_gp = s_gp[2] ^ s_gp[1], e_ov = s_ov[2] ^ s_ov[1], e_lt = s_lt[2] ^ s_lt[1];
    wire e_ad = s_ad[2] ^ s_ad[1];          // a sweep is in: revpwr has been steady since before the toggle
    reg [15:0] hw = 16'd0;
    always @(posedge clk) if (e_hw) hw <= hw_in;

    // ---------------------------------------------------------------- milliseconds
    reg [16:0] msc = 17'd0;
    wire       ms = (msc == MS_CLKS - 17'd1);
    always @(posedge clk) msc <= ms ? 17'd0 : msc + 17'd1;
    reg [14:0] qmc = 15'd0;                 // quarter milliseconds (stock's CW timers)
    wire       qms = (qmc == 15'd19199);
    always @(posedge clk) qmc <= qms ? 15'd0 : qmc + 15'd1;

    // ---------------------------------------------------------------- commands
    reg [31:0] freq = 32'd0;
    reg        clr = 1'b0, lpbk = 1'b0, tune = 1'b0, kj_en = 1'b0, cwlin = 1'b0;
    reg [3:0]  psp = 4'd15;
    reg [9:0]  hang = 10'd0;                // the key jack's CW hang, ms (0x10, as stock)
    reg [15:0] tamp = 16'd0;
    reg [7:0]  settle = 8'd10, rfd = 8'd30, ptto = 8'd20, wd = 8'd200;
    reg [11:0] maxkd = 12'd120;             // the maximum key-down, s: 0x36 [31:28] its high bits (CAPS bit 1)
    reg [11:0] rtrip = 12'hfff;
    reg [15:0] hold = 16'd15;
    reg [6:0]  pref = 7'd20;
    // VNA scan (stock: vna_scanner, vna_count points): the TX NCO (and DDC 0's) steps by vstep every vdw x 256
    // ticks, vpts points from 0x33's frequency, round and round; point 0 first at the tick whose low 32 bits are vstart
    reg [15:0] vpts = 16'd0, vdw = 16'd0;
    reg [31:0] vstep = 32'd0, vstart = 32'd0;
    reg        varm = 1'b0;
    wire       scan = vna && (vpts != 16'd0);
    wire       vgo = varm && scan && (ticks[31:0] == vstart);   // the scan's start
    reg        allow_cmd = 1'b0;
    always @(posedge clk) begin
        clr <= 1'b0;
        allow_cmd <= 1'b0;
        if (cmd_rqst) case (cmd_addr)
            6'h09: vna <= cmd_data[23];
            6'h10: hang <= {cmd_data[31:24], cmd_data[17:16]};
            6'h18: begin vpts <= cmd_data[15:0]; vdw <= cmd_data[31:16]; end
            6'h19: vstep <= cmd_data;
            6'h1a: begin vstart <= cmd_data; varm <= 1'b1; end
            6'h17: pref <= cmd_data[6:0];
            6'h33: freq <= cmd_data;
            6'h34: begin
                allow_cmd <= 1'b1; clr <= cmd_data[1]; kj_en <= cmd_data[2]; lpbk <= cmd_data[3];
                tune <= cmd_data[4]; cwlin <= cmd_data[5]; ptt_off <= cmd_data[6]; psp <= cmd_data[11:8]; tamp <= cmd_data[31:16];
            end
            6'h35: begin settle <= cmd_data[15:8]; rfd <= cmd_data[23:16]; ptto <= cmd_data[31:24]; end
            6'h36: begin wd <= cmd_data[7:0]; maxkd <= {cmd_data[31:28], cmd_data[15:8]}; rtrip <= cmd_data[27:16]; end
            6'h37: hold <= cmd_data[15:0];
            default: ;
        endcase
        if (vgo && !(cmd_rqst && cmd_addr == 6'h1a)) varm <= 1'b0;
    end
    assign loopback = lpbk;

    // ---------------------------------------------------------------- VNA scan, the NCO word
    reg        vrun = 1'b0;
    reg [15:0] vk = 16'd0;
    reg [23:0] vdc = 24'd0;
    reg [31:0] vf = 32'd0;
    reg [31:0] nco_d = 32'd0;
    reg        vna_d = 1'b0;
    reg [1:0]  rcnt = 2'd0;
    always @(posedge clk) begin
        if (!scan) vrun <= 1'b0;
        else if (vgo) begin
            vrun <= 1'b1; vk <= 16'd0; vf <= freq; vdc <= {vdw, 8'd0} - 24'd1;
        end else if (vrun) begin
            if (vdc == 24'd0) begin
                vdc <= {vdw, 8'd0} - 24'd1;
                if (vk == vpts - 16'd1) begin vk <= 16'd0; vf <= freq; end
                else begin vk <= vk + 16'd1; vf <= vf + vstep; end
            end else vdc <= vdc - 24'd1;
        end
        nco <= vrun ? vf : freq;
        // VNA: both phases held at 0 for 3 clocks from any change of the word (or VNA on), so that at each
        // frequency the TX-to-DDC phase is the same, whatever came before (stock resets them once)
        nco_d <= nco; vna_d <= vna;
        if (vna && (nco != nco_d || !vna_d)) rcnt <= 2'd3; else if (rcnt != 2'd0) rcnt <= rcnt - 2'd1;
        nco_rst <= vna && (rcnt != 2'd0 || nco != nco_d || !vna_d);
    end
    assign ps_pair  = oc_tx ? psp : 4'd15;  // (the whole TX period, as stock's tx_on)
    // rf_delay in clocks (x 76800 = 2^16 + 2^13 + 2^11 + 2^10), the pre-fill in samples (x 48)
    reg [12:0] pref_n = 13'd960;
    reg [11:0] wd_ms = 12'd2000;            // the watchdog in ms
    always @(posedge clk) begin
        pref_n <= pref * 6'd48;             // (DSP)
        wd_ms  <= wd * 4'd10;
    end
    wire [15:0] hold_ms = (hold < 16'd5) ? 16'd5 : hold;   // the chain's tail (~2.7 ms) is always inside the hold

    // ---------------------------------------------------------------- the chain
    reg               align = 1'b0;
    reg signed [15:0] xi = 0, xq = 0;       // FIR input (taken when the FIR writes it, just before its req)
    wire              fir_req, cic_req;
    reg [7:0] zrun = 8'hff;                 // zero samples into the FIR in a row (saturating)
    wire      chain_idle = (zrun >= 8'd160);    // the chain holds no sample: all its state is 0 (the CIC is cleared)
    wire signed [19:0] y1_r, y1_i;
    wire signed [15:0] y2_r, y2_i;
    ko_firint fir_i (.clock(clk), .sync(align), .calc(cic_req), .req(fir_req), .x_real(xi), .x_imag(xq),
        .y_real(y1_r), .y_imag(y1_i));
    ko_cicint #(.RRRR(200), .IBITS(20), .OBITS(16), .GBITS(31)) cic_i (.clock(clk), .sync(align), .clr(chain_idle), .req(cic_req),
        .x_real(y1_r), .x_imag(y1_i), .y_real(y2_r), .y_imag(y2_i));
    reg  [18:0] lev = 19'd0;                // the CW envelope's position: 0 .. MAXL, one step a clock
    // its shape: raised cosine (a table of 156 points, interpolated: within 1.4 of 19,840), or stock's linear
    // (0x34 [5]); the same 4.13 ms and the same half-way points, so element lengths are kept
    reg  [7:0]  sk = 8'd0;
    reg  [10:0] fr1 = 11'd0, fr2 = 11'd0;
    reg  [14:0] ln1 = 15'd0, ln2 = 15'd0, ln3 = 15'd0, b3 = 15'd0;
    reg  [2:0]  nz = 3'd0;
    (* romstyle = "M9K" *) reg [22:0] shp = 23'd0;
    reg  [18:0] pm = 19'd0;
    reg  signed [15:0] cwv = 16'sd0;
    reg         cwo = 1'b0;
    always @(posedge clk) begin
        sk <= lev[18:11]; fr1 <= lev[10:0]; ln1 <= lev[18:4]; nz[0] <= (lev != 19'd0);
        case (sk)
`include "ko_cwshape.vh"
            default: shp <= {15'd19840, 8'd0};
        endcase
        fr2 <= fr1; ln2 <= ln1; nz[1] <= nz[0];
        pm <= shp[7:0] * fr2 + 19'd1024; b3 <= shp[22:8]; ln3 <= ln2; nz[2] <= nz[1];
        cwv <= {1'b0, cwlin ? ln3 : b3 + {7'd0, pm[18:11]}};
        cwo <= nz[2];
    end
    // stock: tx_i = cw ? level : y2_i, tx_q = cw ? 0 : y2_r
    ko_mixtx mix_i (.clock(clk), .rst(nco_rst), .freq(nco), .y2_r(cwo ? 16'sd0 : y2_r), .y2_i(cwo ? cwv : y2_i), .dac(dac));

    // ---------------------------------------------------------------- bursts
    localparam S_OFF = 3'd0, S_IDLE = 3'd1, S_WAIT = 3'd2, S_SEQ = 3'd3, S_KEY = 3'd4, S_END = 3'd5, S_DISC = 3'd7;
    reg [2:0]  st = S_OFF;
    reg        tun = 1'b0;                  // the keyed state is the tune carrier
    reg        seqd = 1'b0;                 // sequenced: T/R on and rf_delay passed (a burst may key at once)
    reg        sq_ph = 1'b0, en_ph = 1'b0;
    reg [15:0] tms = 16'd0;                 // ms in this phase
    // the burst playing (act) and the one waiting behind it (pend)
    reg [3:0]  a_b = 4'd0, p_b = 4'd0;      // burst number tags (low 4 bits)
    reg        a_end = 1'b0, a_ab = 1'b0, p_v = 1'b0, p_end = 1'b0, p_ab = 1'b0, p_sched = 1'b0, p_fmt = 1'b0;
    reg [15:0] a_pe = 16'd0, p_pe = 16'd0, p_pb = 16'd0;
    reg [47:0] p_tick = 48'd0;              // the start tick - D_ALIGN: the chain restart
    reg        a_sched = 1'b0, a_fmt = 1'b0;
    // CW
    localparam [18:0] MAXL = 19'h4d800;     // stock's MAX_CWLEVEL
    reg        kj = 1'b0;                   // the keying is the key jack's
    reg        kq = 1'b0;                   // key jack: 0 CWTX, 1 CWHANG (stock's states)
    reg [9:0]  ktm = 10'd0;                 // its element delay timer, quarter ms
    reg [11:0] khg = 12'd0;                 // its hang, quarter ms
    reg        bkey = 1'b0, bk_n = 1'b0;    // CW burst: the key now, the next sample's
    reg        kcw = 1'b0;                  // the latest keying was CW (for HLS1's key-on / key-off)
    reg [9:0]  d4 = 10'd0;
    reg [11:0] hang4 = 12'd0;
    always @(posedge clk) begin d4 <= {rfd, 2'b00}; hang4 <= {hang, 2'b00}; end
    reg [47:0] cd = 48'd0;                  // scheduled: clocks to the chain restart
    reg [24:0] rf_clk1 = 25'd0;             // rf_delay + 1 ms, in clocks: sequencing starts then (ms steps are coarse)
    reg        w_first = 1'b0, w_prep = 1'b0;
    reg [47:0] kon = 48'd0, koff = 48'd0;
    reg [47:0] pd = 48'd0;                  // the waiting burst's chain restart, in clocks from now
    reg        t_off = 1'b0;                // a tune ended by the gateware: not again until 0x34 [4] is 0
    reg        p_rdy = 1'b0;                // the waiting burst's pd is its own (a clock after its START)
    reg        k_first = 1'b0;              // no nonzero sample taken yet in this keying
    always @(posedge clk) begin
        rf_clk1 <= {(rfd + 9'd1) * 15'd75, 10'd0};     // (rf_delay + 1 ms) x 76,800 (DSP)
        pd <= p_tick - ticks;               // (p_tick: the start tick - D_ALIGN)
    end
    // sample preparation
    reg [2:0]  f_ph = 3'd0;
    reg        nxt_v = 1'b0;
    reg signed [15:0] ni = 0, nq = 0, si = 0, sq = 0;
    reg [8:0]  g = 9'd256;                  // gain, /256
    reg        ramp = 1'b0;                 // ramping down
    reg        starve = 1'b0;               // the ring ran empty (underrun): fading out, or out, until samples come
    reg  [7:0] sms = 8'd0;                  // ms it has been empty
    reg signed [25:0] m = 0;
    reg [15:0] clr_to = 16'd0;              // skip-clear target
    reg        clring = 1'b0;
    // safety
    reg [11:0] wdc = 12'd0;
    reg [9:0]  msk = 10'd0;
    reg [11:0] kds = 12'd0;                 // s keyed (to 4095: an hour and more)
    reg [1:0]  rv = 2'd0;                   // sweeps in a row over the reflected-power trip (2: trip)
    reg [15:0] flt = 16'd0;
    reg [6:0]  t100 = 7'd0;
    wire       rv_trip = rv == 2'd2;
    // the AD9866 PLL lost lock (the ADC/DAC clock glitched): what is on air is not to be trusted; ends this transmission
    reg        ckb = 1'b0;
    wire       stop = !allowed || !s_tmp[1] || s_inh[1] || rv_trip || kds >= maxkd || ckb;
    // the reason a stop latches (the first that applies; TX not allowed: none, the watchdog's own bit or the host's)
    wire       why_t = allowed && !s_tmp[1];
    wire       why_i = allowed && s_tmp[1] && s_inh[1];
    wire       why_r = allowed && s_tmp[1] && !s_inh[1] && rv_trip;
    wire       why_k = allowed && s_tmp[1] && !s_inh[1] && !rv_trip && kds >= maxkd;
    wire       why_c = allowed && s_tmp[1] && !s_inh[1] && !rv_trip && kds < maxkd && ckb;
    wire       jk = s_ky[1] && kj_en, jr = s_rg[1] && kj_en;     // the key jack, if enabled
    wire       kdn = jk && !stop;
    // the envelope rises while keyed; falls otherwise, except during the key jack's element delay after key-up
    wire       cw_up = (st == S_KEY) && (kj ? (!kq && kdn) : (a_fmt && bkey && !ramp));
    wire       cw_dn = !(kj && !kq && ktm != 10'd0);
    reg  [7:0] in_d = 8'd0;
    reg  [2:0] st_d = 3'd0;
    reg  [15:0] flt_d = 16'd0;

    wire [15:0] lvl = hw - rpos;
    wire        have = (rpos != hw);        // a sample is there (the ring holds no more than 2040)

    always @(posedge clk) begin
        align <= 1'b0;
        rwe <= 1'b0;
        st_d <= st; flt_d <= flt;

        // ---- CW envelope
        if (cw_up) begin if (lev != MAXL) lev <= lev + 19'd1; end
        else if (cw_dn && lev != 19'd0) lev <= lev - 19'd1;
        if (st == S_KEY && (kj || a_fmt) && lev != 19'd0) begin
            koff <= ticks; kcw <= 1'b1;
            if (k_first) begin kon <= ticks; k_first <= 1'b0; end
        end

        // ---- mailboxes
        p_rdy <= p_v && !e_st;
        if (e_st) begin
            p_v <= 1'b1; p_b <= st_burst[3:0]; p_pb <= st_pb; p_sched <= st_sched;
            p_tick <= st_tick - {32'd0, D_ALIGN};
            p_fmt <= st_fmt; p_end <= 1'b0; p_ab <= 1'b0;
        end
        if (e_en) begin
            if (p_v && (en_burst[3:0] == p_b) && !(e_st)) begin p_end <= 1'b1; p_pe <= en_pe; p_ab <= en_abort; end
            else if (st != S_IDLE && st != S_OFF && en_burst[3:0] == a_b) begin
                a_end <= 1'b1; a_pe <= en_pe; a_ab <= en_abort;
                if (en_abort && st == S_KEY && !tun && !kj) ramp <= 1'b1;
            end
        end

        // ---- faults (latched until cleared)
        if (clr) flt <= 16'd0;
        if (e_gp) flt[2] <= 1'b1;
        if (e_ov) flt[1] <= 1'b1;
        if (e_lt) flt[3] <= 1'b1;

        // ---- the clock: a lock loss stops a transmission; idle, it is forgotten
        if (s_ck[2] ^ s_ck[1]) ckb <= 1'b1;
        else if (st == S_IDLE || st == S_OFF) ckb <= 1'b0;

        // ---- watchdog, TX allowed
        if (ms) wdc <= (wdc == 12'hfff) ? wdc : wdc + 12'd1;
        if (cmd_rqst || e_pk) wdc <= 12'd0;
        if (allow_cmd) allowed <= cmd_data[0];
        else if (allowed && wdc >= wd_ms) begin allowed <= 1'b0; flt[4] <= 1'b1; end

        // ---- how long the ring has been empty
        if (!starve) sms <= 8'd0;
        else if (ms && sms != 8'hff) sms <= sms + 8'd1;

        // ---- key-down limit, reflected power
        // (two sweeps in a row, 4 to 8 ms: one corrupt sweep that passed ko_slowadc's checks can't trip it)
        if (e_ad) rv <= (revpwr > rtrip) ? (rv_trip ? rv : rv + 2'd1) : 2'd0;
        if (ms) begin
            if (st == S_KEY) begin
                msk <= (msk == 10'd999) ? 10'd0 : msk + 10'd1;
                if (msk == 10'd999 && kds != 12'hfff) kds <= kds + 12'd1;
            end else begin msk <= 10'd0; kds <= 8'd0; end
        end

        // ---- skip-clear: zero the ring from rpos up to clr_to (bursts dropped or cut short)
        if (clring) begin
            if (rpos == clr_to) clring <= 1'b0;
            else begin ra <= rpos[10:0]; rwe <= 1'b1; rpos <= rpos + 16'd1; rp_tgl <= ~rp_tgl; end
        end

        // ---- the FIR takes a sample: the prepared one goes in
        if (fir_req) begin
            if (st == S_KEY && nxt_v && a_fmt) begin
                bkey <= bk_n; nxt_v <= 1'b0;    // CW burst: the key bit; the FIR gets zeros
                xi <= 16'sd0; xq <= 16'sd0;
                zrun <= (zrun == 8'hff) ? zrun : zrun + 8'd1;
            end else if (st == S_KEY && nxt_v) begin
                xi <= ni; xq <= nq; nxt_v <= 1'b0;
                zrun <= (ni != 16'sd0 || nq != 16'sd0) ? 8'd0 : ((zrun == 8'hff) ? zrun : zrun + 8'd1);
                if (ni != 16'sd0 || nq != 16'sd0) begin
                    koff <= ticks; kcw <= 1'b0;
                    if (k_first) begin kon <= ticks; k_first <= 1'b0; end
                end
            end else begin
                xi <= 16'sd0; xq <= 16'sd0;
                zrun <= (zrun == 8'hff) ? zrun : zrun + 8'd1;
                if (st != S_KEY) bkey <= 1'b0;
            end
            if (st == S_KEY && !kj) f_ph <= 3'd1;   // prepare the next
        end

        // ---- sample preparation (f_ph 1: decide; 2, 3: ring read; 4..6: gain)
        case (f_ph)
            3'd1: begin
                if (st != S_KEY && st != S_WAIT) begin
                    si <= 16'sd0; sq <= 16'sd0; bk_n <= 1'b0; f_ph <= 3'd4;  // (ending: the ring is the clearing's)
                end else if (tun) begin
                    si <= tamp[15:1]; sq <= 16'sd0; f_ph <= 3'd4;
                    if (!tune || stop) ramp <= 1'b1;
                end else if (a_end && rpos == a_pe) begin
                    si <= 16'sd0; sq <= 16'sd0; bk_n <= 1'b0; f_ph <= 3'd4;  // the burst is over
                end else if (have) begin
                    ra <= rpos[10:0]; f_ph <= 3'd2; starve <= 1'b0;
                    if (stop) ramp <= 1'b1;
                end else begin
                    // underrun: hold the last (si, sq) and fade out (the gain); a CW burst's key up; keyed still
                    f_ph <= 3'd4; bk_n <= 1'b0;
                    if (!ramp) flt[0] <= 1'b1;
                    starve <= 1'b1;
                    if (stop || sms >= STARVE_MS) ramp <= 1'b1;
                end
            end
            3'd2: f_ph <= 3'd3;                 // the ring's output is registered now
            3'd3: begin
                si <= rq[31:16]; sq <= rq[15:0]; bk_n <= rq[16];   // (format 1: u32 bit 0, the key)
                rwe <= 1'b1;                    // zero it behind us
                rpos <= rpos + 16'd1; rp_tgl <= ~rp_tgl;
                f_ph <= 3'd4;
            end
            3'd4: begin m <= si * $signed({1'b0, g}); f_ph <= 3'd5; end
            3'd5: begin ni <= m[23:8]; m <= sq * $signed({1'b0, g}); f_ph <= 3'd6; end
            3'd6: begin nq <= m[23:8]; nxt_v <= 1'b1; f_ph <= 3'd0; end
            default: ;
        endcase

        // ---- the state machine
        if (ms) tms <= tms + 16'd1;
        if (!tune) t_off <= 1'b0;
        if (cd != 48'd0 && !cd[47]) cd <= cd - 48'd1;
        case (st)
            S_OFF: begin
                tx_en <= 1'b0; tr <= 1'b0; oc_tx <= 1'b0; seqd <= 1'b0;
                if (allowed) st <= S_IDLE;
            end

            S_IDLE: begin
                g <= 9'd256; ramp <= 1'b0; starve <= 1'b0; tun <= 1'b0; seqd <= 1'b0;
                if (!allowed) st <= S_OFF;
                else if (p_rdy && !clring) begin
                    // take the waiting burst
                    p_v <= 1'b0; a_b <= p_b; a_end <= p_end; a_pe <= p_pe; a_ab <= p_ab; a_sched <= p_sched;
                    a_fmt <= p_fmt;
                    if (rpos != p_pb) begin clr_to <= p_pb; clring <= 1'b1; end
                    if (p_end && p_ab) begin st <= S_DISC; end
                    else begin
                        st <= S_WAIT; w_first <= 1'b1; w_prep <= 1'b0; nxt_v <= 1'b0;
                        cd <= p_sched ? pd : 48'd0;
                    end
                end else if ((jk || jr) && !stop) begin
                    // the key jack: sequence, then stock's CW states
                    kj <= 1'b1; a_fmt <= 1'b0; nxt_v <= 1'b0; st <= S_SEQ; sq_ph <= 1'b0; tms <= 16'd0;
                    ktm <= d4;                  // the first element's delay, in stock's quarter ms
                    oc_tx <= 1'b1; tx_en <= 1'b1;
                end else if (tune && !t_off && !stop) begin
                    tun <= 1'b1; a_fmt <= 1'b0; g <= 9'd0; st <= S_SEQ; sq_ph <= 1'b0; tms <= 16'd0;
                    oc_tx <= 1'b1; tx_en <= 1'b1;
                end else if (!clring && rpos != hw) begin
                    // no burst, yet samples in the ring: a burst's that ended here before the host stopped sending
                    // (an underrun of STARVE_MS, a trip): cleared as they come, so they don't fill the ring against
                    // the next burst (a burst's START comes a datagram before its samples move hw)
                    clr_to <= hw; clring <= 1'b1;
                end
            end

            S_DISC: begin                       // drop the burst: clear it from the ring as it arrives
                // (with the relays on, through the hold and key-up)
                if (!clring && (!allowed || (a_end && rpos == a_pe))) begin
                    st <= oc_tx ? S_END : S_IDLE; en_ph <= 1'b0; tms <= 16'd0;
                end else if (!clring) begin
                    if (a_end) begin clr_to <= a_pe; clring <= 1'b1; end
                    else if (rpos != hw) begin clr_to <= hw; clring <= 1'b1; end
                end
            end

            S_WAIT: begin
                w_first <= 1'b0;
                if (clring) ;                   // the ring is being cleared up to this burst
                else if (stop || (a_end && a_ab)) begin
                    if (a_ab) flt[10] <= 1'b1;
                    if (stop) begin if (why_t) flt[6] <= 1'b1; if (why_i) flt[5] <= 1'b1; if (why_r) flt[7] <= 1'b1; if (why_k) flt[9] <= 1'b1; if (why_c) flt[11] <= 1'b1; end
                    st <= S_DISC;
                end
                else if (a_sched) begin
                    if (w_first && (cd[47] || (!seqd && cd < {23'd0, rf_clk1}))) begin
                        flt[8] <= 1'b1; st <= S_DISC;                          // too late to sequence
                    end else if (!seqd && cd <= {23'd0, rf_clk1}) begin
                        st <= S_SEQ; sq_ph <= 1'b0; tms <= 16'd0; oc_tx <= 1'b1; tx_en <= 1'b1;
                    end else if (seqd && cd == 48'd8) f_ph <= 3'd1;         // prepare sample 0
                    else if (seqd && cd == 48'd0) begin
                        if (!chain_idle || !nxt_v) begin flt[8] <= 1'b1; st <= S_DISC; end
                        else begin align <= 1'b1; st <= S_KEY; k_first <= 1'b1; end
                    end
                end else if (!seqd) begin
                    // immediate: the relays at once (as stock's PRETX), the pre-fill meanwhile; RF when both are
                    // done, so a steady stream needs max(pre-fill, rf_delay) of ring, not their sum
                    st <= S_SEQ; sq_ph <= 1'b0; tms <= 16'd0; oc_tx <= 1'b1; tx_en <= 1'b1;
                end else if ((lvl >= {3'd0, pref_n}) || a_end) begin
                    if (chain_idle) begin
                        // restart the chain with sample 0 in the FIR's input
                        if (!w_prep) begin f_ph <= 3'd1; w_prep <= 1'b1; end
                        else if (nxt_v) begin align <= 1'b1; st <= S_KEY; k_first <= 1'b1; end
                    end else begin
                        // straight on from the last burst (its tail still in the chain): no restart
                        st <= S_KEY; f_ph <= 3'd1; k_first <= 1'b1;
                    end
                end
            end

            S_SEQ: begin
                if (stop || (!tun && !kj && a_end && a_ab) || (kj && !jk && !jr)) begin
                    // (the key jack released before the delay: stock's PRETX drops it too)
                    if (!tun && !kj && a_ab) flt[10] <= 1'b1;
                    if (stop) begin if (why_t) flt[6] <= 1'b1; if (why_i) flt[5] <= 1'b1; if (why_r) flt[7] <= 1'b1; if (why_k) flt[9] <= 1'b1; if (why_c) flt[11] <= 1'b1; end
                    st <= S_END; en_ph <= 1'b0; tms <= 16'd0;
                    if (!tun && !kj) begin clr_to <= a_end ? a_pe : hw; clring <= 1'b1; end
                end else if (!sq_ph) begin
                    if (tms >= {8'd0, settle}) begin tr <= 1'b1; sq_ph <= 1'b1; end
                    if (kj && qms && ktm != 10'd0) ktm <= ktm - 10'd1;
                end else if (kj && !jr && ktm != 10'd0) begin
                    if (qms) ktm <= ktm - 10'd1;    // (the ms steps are coarse: the rest of D, exactly)
                end else if (tms >= {8'd0, rfd}) begin
                    seqd <= 1'b1;
                    if (tun) begin st <= S_KEY; f_ph <= 3'd1; k_first <= 1'b1; end
                    else if (kj) begin
                        // the sequencing was the first element's delay (stock: PRETX's)
                        st <= S_KEY; k_first <= 1'b1; kq <= !jk; ktm <= 10'd0; khg <= 12'd0;
                    end
                    else begin st <= S_WAIT; w_first <= 1'b0; w_prep <= 1'b0; nxt_v <= 1'b0; end
                end
            end

            S_KEY: if (kj) begin
                // the key jack, stock's CWTX / CWHANG (radio.v) with D = rf_delay for the TX buffer latency
                if (!kq) begin
                    if (kdn) ktm <= jr ? 10'd0 : d4;
                    else if (stop) ktm <= 10'd0;
                    else if (ktm != 10'd0) begin if (qms) ktm <= ktm - 10'd1; end
                    if (!kdn && (stop || ktm == 10'd0) && lev == 19'd0) begin
                        ktm <= d4; khg <= jr ? 12'd0 : hang4; kq <= 1'b1;
                    end
                end else if (stop || (!kdn && khg == 12'd0 && !jr)) begin
                    if (stop) begin
                        if (why_t) flt[6] <= 1'b1; if (why_i) flt[5] <= 1'b1; if (why_r) flt[7] <= 1'b1; if (why_k) flt[9] <= 1'b1; if (why_c) flt[11] <= 1'b1;
                    end
                    st <= S_END; en_ph <= 1'b0; tms <= 16'd0;
                end else if (kdn && jr) begin
                    ktm <= 10'd0; khg <= 12'd0; kq <= 1'b0;
                end else if (kdn) begin
                    if (ktm != 10'd0) begin if (qms) ktm <= ktm - 10'd1; end
                    else begin ktm <= d4; kq <= 1'b0; end
                end else if (khg != 12'd0) begin
                    if (qms) khg <= khg - 12'd1;
                end
            end else begin
                // tune: ramp up; anything ending: the ramp down, then the end; an underrun: down, then up when
                // samples come again
                if (tun && !ramp && g != 9'd256 && fir_req) g <= g + 9'd1;
                if (ramp && fir_req) begin
                    if (g != 9'd0) g <= g - 9'd1;
                end
                if (!tun && !ramp && fir_req) begin
                    if (starve) begin if (g != 9'd0) g <= g - 9'd1; end
                    else if (g != 9'd256) g <= g + 9'd1;
                end
                if (ramp && (a_fmt ? lev == 19'd0 : g == 9'd0) && f_ph == 3'd0) begin
                    if (stop) begin
                        if (why_t) flt[6] <= 1'b1; if (why_i) flt[5] <= 1'b1; if (why_r) flt[7] <= 1'b1; if (why_k) flt[9] <= 1'b1; if (why_c) flt[11] <= 1'b1;
                    end
                    if (a_ab && !tun) flt[10] <= 1'b1;
                    if (tun && tune) t_off <= 1'b1;
                    st <= S_END; en_ph <= 1'b0; tms <= 16'd0;
                    nxt_v <= 1'b0;
                    if (!tun) begin clr_to <= a_end ? a_pe : hw; clring <= 1'b1; end
                end else if (!tun && a_end && rpos == a_pe && !ramp && f_ph == 3'd0 &&
                             (a_fmt ? (!bkey && !bk_n && lev == 19'd0) : fir_req)) begin
                    st <= S_END; en_ph <= 1'b0; tms <= 16'd0;
                end
            end

            S_END: begin
                tun <= 1'b0; kj <= 1'b0; ramp <= 1'b0; starve <= 1'b0; g <= 9'd256;
                if (!en_ph) begin
                    if (p_rdy && !stop && !clring && (!p_sched || pd[47:22] == 26'd0)) begin
                        // the next burst: T/R still on
                        p_v <= 1'b0; a_b <= p_b; a_end <= p_end; a_pe <= p_pe; a_ab <= p_ab; a_sched <= p_sched;
                        a_fmt <= p_fmt;
                        if (p_end && p_ab) st <= S_DISC;
                        else begin
                            st <= S_WAIT; w_first <= 1'b1; w_prep <= 1'b0; nxt_v <= 1'b0;
                            cd <= p_sched ? pd : 48'd0;
                        end
                    end else if (tms >= hold_ms) begin tr <= 1'b0; seqd <= 1'b0; en_ph <= 1'b1; tms <= 16'd0; end
                end else if (tms >= {8'd0, ptto}) begin
                    oc_tx <= 1'b0; tx_en <= 1'b0; st <= allowed ? S_IDLE : S_OFF;
                end
            end

            default: st <= S_OFF;
        endcase

        // ---- HLS1: a send on a change, and every 100 ms while allowed
        if (ms && allowed) t100 <= (t100 == 7'd99) ? 7'd0 : t100 + 7'd1;
        in_d <= {5'd0, s_inh[1], s_rg[1], s_ky[1]};
        if ((st_d != st) || (flt_d != flt) || (in_d != {5'd0, s_inh[1], s_rg[1], s_ky[1]}) ||
            (ms && allowed && t100 == 7'd99)) hls_tgl <= ~hls_tgl;
        ack <= s_lk[1];
        if (!s_lk[1]) begin
            h_level <= lvl; h_faults <= flt; h_now <= ticks; h_in <= in_d;
            h_kon  <= kon  + (kcw ? 48'd0 : {16'd0, L_ON});
            h_koff <= koff + (kcw ? {40'd0, L_CWOFF} : {16'd0, L_OFF});
            h_state <= (st == S_OFF) ? 8'd0 : (st == S_IDLE || st == S_DISC) ? 8'd1 : (st == S_WAIT) ? 8'd2 :
                       (st == S_SEQ) ? 8'd3 : (st == S_KEY) ? (tun ? 8'd6 : kj ? 8'd7 : 8'd4) : 8'd5;
        end
    end
endmodule

`default_nettype wire
