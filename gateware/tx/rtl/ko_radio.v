// ko_radio: the receive DSP. NDDC DDCs (15 by default) in the kiwi-offload stream format, or one wideband stream
// (0-30 MHz).
//
//   ADC -> ceil(NDDC/2) x mix2 (two NCO channels each: DDCs 0..NDDC-1; an odd count leaves the last one's second
//          channel unused)
//       -> per DDC: ko_s1 first-stage integrators (decimation 50)
//       -> ceil(NDDC/2) x ko_cic_engine (two DDCs each: first-stage combs, second stage N = 4, R2 = 1..20)
//       -> shared scaler (per-DDC shift, round, saturate to 17 bits)
//       -> NFIR x ko_fir (decimate by 2; copy c serves DDCs c, c+NFIR, c+2*NFIR, c+3*NFIR: each copy has the
//          throughput for 4 DDCs, so NFIR >= ceil(NDDC/4))
//       -> ko_pack -> stream FIFO (32-bit words, read in the Ethernet clock domain)
//   wideband: ko_wb -> the same FIFO: the ADC samples themselves, 76.8 MS/s real (0..38.4 MHz), B bits
//
// Output rate of a DDC: 76.8 MHz / (2 * 50 * R2) = 768 kHz / R2 (R2 = 1..20: 768 kHz down to 38.4 kHz).
//
// Commands (cmd_addr / cmd_data, from the HL2 command channel):
//   0x20 + n  phase increment of NCO channel n (n = 0..NDDC-1), 32 bits: f / 76.8 MHz * 2^32
//   0x30      {ddc[31:28], 3'b0, cfg[24:0]}: a DDC's kiwi-offload config word (enable cfg[22], mantissa cfg[21:19],
//             R in cfg[8:0] and cfg[24], carried in the marker); resets the DDC: a marker follows its release
//   0x31      {ddc[31:28], ..., shift[12:8], 3'b0, r2[4:0]}: second-stage decimation R2 (1..20) and the output
//             shift (send before the 0x30 that applies it)
//   0x38      full-band snapshots (SNAP_AW > 0): [0] enable, [23:8] period in 1024-clock units (750: 100 a second)
//   0x32      global: [0] wideband mode, [2:1] wideband bits (0: 11, 1: 10, 2: 8, 3: 12), [6:4] wideband gain
//             (x 2^g)
// Scaling: the scaler's output is round(v / 2^shift) with v the second stage's output, v = x * (50^4 / 2^23) * R2^4
// for an 18-bit-scale mixer output x. shift = ceil(4 * log2(R2)) keeps unity gain to within 6 dB.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_radio #(
    parameter WIDEBAND = 1,
    parameter NDDC = 15,                    // 1..15
    parameter NFIR = 4,                     // FIR copies, ceil(NDDC/4)..4
    parameter SNAP_AW = 0                   // full-band snapshots: 2^(SNAP_AW+1) samples (0: none); ko_pack
) (
    input  wire        clk,                 // 76.8 MHz
    input  wire        clk_2x,              // 153.6 MHz
    input  wire        run,                 // (clk domain)
    input  wire [11:0] rx_data,             // ADC
    input  wire [11:0] tx_dac,              // the TX DAC samples (PureSignal)
    input  wire  [3:0] ps_pair,             // the mixer pair (DDCs 2n, 2n+1) that sees tx_dac in place of the ADC
    input  wire        vna,                 // VNA: DDC 0's NCO runs on the TX NCO's word, reset with it
    input  wire [31:0] vna_nco,
    input  wire        vna_rst,
    output wire [47:0] ticks_o,             // the ADC tick (markers, snapshots; the TX uses it)
    input  wire [5:0]  cmd_addr,
    input  wire [31:0] cmd_data,
    input  wire        cmd_rqst,            // (clk domain pulse)
    // stream FIFO, read side
    input  wire        rd_clk,
    input  wire        rd_req,
    output wire [31:0] rd_data,
    output wire [10:0] rd_used,
    output wire        rd_empty,
    output reg         wb_mode = 1'b0,      // (clk domain; pseudo-static)
    // ADC status, renewed every 2^16 clocks (0.85 ms) with adc_tgl toggling: {clipped samples counted (16 bits,
    // wrapping; at most 255 a window), 5'b0, the window's peak magnitude (11 bits, 2047 = full scale)}, and the
    // window's end: ADC tick adc_win * 2^16 (the host maps ticks to its clock with it)
    output reg  [31:0] adc_stat = 32'd0,
    output reg  [31:0] adc_win = 32'd0,
    output reg         adc_tgl = 1'b0
);
    // ---------------------------------------------------------------- configuration
    localparam NE = (NDDC + 1) / 2;         // mixers = CIC engines
    reg [31:0] phi [0:15];
    // a DDC's kiwi cfg word: whole in a small RAM (read only for markers), enable and mantissa code in registers
    (* ramstyle = "M9K, no_rw_check" *) reg [24:0] cfgm [0:15];
    reg [NDDC-1:0] en_r = {NDDC{1'b0}};
    reg [2:0]  mc_r [0:15];
    reg [4:0]  r2  [0:15];
    reg [4:0]  shf [0:15];
    reg [1:0]  wb_bcode = 2'd0;
    reg [2:0]  wb_gain = 3'd0;
    reg [23:0] snap_cfg = 24'd0;
    reg [NDDC-1:0] rst_mask = {NDDC{1'b1}};
    reg [7:0]  rst_cnt = 8'd255;
    reg        run_d = 1'b0;
    reg [4:0]  fl_cnt = 5'd31;
    integer n;
    initial begin
        for (n = 0; n < 16; n = n + 1) phi[n] = 32'd0;
        for (n = 0; n < 16; n = n + 1) begin cfgm[n] = 25'd0; mc_r[n] = 3'd0; r2[n] = 5'd1; shf[n] = 5'd0; end
    end
    wire [3:0] cd = cmd_data[31:28];
    always @(posedge clk) begin
        run_d <= run;
        if (rst_cnt != 0) rst_cnt <= rst_cnt - 8'd1; else rst_mask <= {NDDC{1'b0}};
        if (fl_cnt != 0) fl_cnt <= fl_cnt - 5'd1;
        if (run && !run_d) begin rst_mask <= {NDDC{1'b1}}; rst_cnt <= 8'd255; end
        if (cmd_rqst) begin
            if (cmd_addr[5:4] == 2'b10 && cmd_addr[3:0] < NDDC) phi[cmd_addr[3:0]] <= cmd_data;   // (others: unused)
            else if (cmd_addr == 6'h30 && cd < NDDC) begin
                cfgm[cd] <= cmd_data[24:0]; en_r[cd] <= cmd_data[22]; mc_r[cd] <= cmd_data[21:19];
                rst_mask[cd] <= 1'b1; rst_cnt <= 8'd255;
            end else if (cmd_addr == 6'h31 && cd < NDDC) begin
                r2[cd]  <= (cmd_data[4:0] == 5'd0) ? 5'd1 : (cmd_data[4:0] > 5'd20) ? 5'd20 : cmd_data[4:0];
                shf[cd] <= cmd_data[12:8];
            end else if (cmd_addr == 6'h38) begin
                snap_cfg <= cmd_data[23:0];
            end else if (cmd_addr == 6'h32) begin
                if (wb_mode != (cmd_data[0] && WIDEBAND != 0)) fl_cnt <= 5'd31;
                wb_mode  <= cmd_data[0] && (WIDEBAND != 0);
                wb_bcode <= cmd_data[2:1];
                wb_gain  <= cmd_data[6:4];
                if (!cmd_data[0]) begin rst_mask <= {NDDC{1'b1}}; rst_cnt <= 8'd255; end   // DDCs restart: markers
            end
        end
    end
    wire flush = !run || (fl_cnt != 0);

    reg [47:0] ticks = 48'd0;
    always @(posedge clk) ticks <= ticks + 48'd1;
    assign ticks_o = ticks;

    // ---------------------------------------------------------------- ADC status (for the host's AGC)
    reg [10:0] a_pk = 11'd0;
    reg [7:0]  a_cl = 8'd0;
    reg [15:0] a_tot = 16'd0;
    reg signed [11:0] a_x = 12'd0;
    always @(posedge clk) begin
        a_x <= rx_data;
        if (ticks[15:0] == 16'd0) begin
            adc_stat <= {a_tot + {8'd0, a_cl}, 5'd0, a_pk};
            adc_win <= ticks[47:16];
            a_tot <= a_tot + {8'd0, a_cl};
            adc_tgl <= ~adc_tgl;
            a_pk <= 11'd0; a_cl <= 8'd0;
        end else begin
            if ((a_x[10:0] ^ {11{a_x[11]}}) > a_pk) a_pk <= a_x[10:0] ^ {11{a_x[11]}};
            if ((a_x == 12'sh7ff || a_x == -12'sd2048) && a_cl != 8'hff) a_cl <= a_cl + 8'd1;
        end
    end

    // ---------------------------------------------------------------- mixers
    reg signed [11:0] adcpipe [0:7];
    // PureSignal (stock: DDCs 1 and 3, one mixer, see the DAC while transmitting): here the pair ps_pair
    always @(posedge clk) for (n = 0; n < 8; n = n + 1) adcpipe[n] <= (ps_pair == n) ? tx_dac : rx_data;
    wire signed [17:0] mi [0:15], mq [0:15];
    // VNA (stock: rx0_phase = the TX phase word, mix2_0 reset with it): registered, off the 153.6 MHz path
    reg [31:0] phi0_m = 32'd0;
    reg        rst0 = 1'b0;
    always @(posedge clk) begin phi0_m <= vna ? vna_nco : phi[0]; rst0 <= vna_rst; end
    genvar g;
    generate for (g = 0; g < NE; g = g + 1) begin : MIX
        mix2 #(.CALCTYPE(5)) mix2_i (
            .clk(clk), .clk_2x(clk_2x), .rst((g == 0) ? rst0 : 1'b0),
            .phi0((g == 0) ? phi0_m : phi[2*g]), .phi1(phi[2*g+1]),
            .adc(adcpipe[g]),
            .mixdata0_i(mi[2*g]), .mixdata0_q(mq[2*g]),
            .mixdata1_i(mi[2*g+1]), .mixdata1_q(mq[2*g+1])
        );
    end endgenerate

    // ---------------------------------------------------------------- first stage
    wire [NDDC-1:0] dsp_rst = rst_mask | {NDDC{flush || wb_mode}};
    wire [15:0] dsp_rst16 = {{(16-NDDC){1'b1}}, dsp_rst};     // DDCs NDDC..15 (absent): held in reset
    wire signed [24:0] s1i [0:15], s1q [0:15];
    generate for (g = 0; g < NDDC; g = g + 1) begin : S1
        ko_s1 s1_i (.clk(clk), .rst(dsp_rst[g]), .xi(mi[g]), .xq(mq[g]), .oi(s1i[g]), .oq(s1q[g]));
    end endgenerate
    generate for (g = NDDC; g < 16; g = g + 1) begin : S1Z
        assign s1i[g] = 25'sd0;
        assign s1q[g] = 25'sd0;
    end endgenerate

    // ---------------------------------------------------------------- CIC engines
    wire        e_stb [0:7];
    wire        e_q   [0:7];
    wire [3:0]  e_ddc [0:7];
    wire [35:0] e_v   [0:7];
    wire [15:0] en16 = {{(16-NDDC){1'b0}}, en_r};
    generate for (g = 0; g < NE; g = g + 1) begin : ENG
        wire [4:0] r2b = (2*g+1 < NDDC) ? r2[2*g+1] : 5'd1;
        wire       enb = en16[2*g+1];
        wire       rsb = dsp_rst16[2*g+1];
        ko_cic_engine #(.OFFSET(3*g), .DDC_A(2*g), .DDC_B(2*g+1)) eng_i (
            .clk(clk),
            .rst({rsb, dsp_rst[2*g]}),
            .en({enb, en_r[2*g]}),
            .r2_a(r2[2*g]), .r2_b(r2b),
            .ai(s1i[2*g]), .aq(s1q[2*g]), .bi(s1i[2*g+1]), .bq(s1q[2*g+1]),
            .o_stb(e_stb[g]), .o_q(e_q[g]), .o_ddc(e_ddc[g]), .o_v(e_v[g])
        );
    end endgenerate
    generate for (g = NE; g < 8; g = g + 1) begin : ENGZ
        assign e_stb[g] = 1'b0; assign e_q[g] = 1'b0; assign e_ddc[g] = 4'd0; assign e_v[g] = 36'd0;
    end endgenerate

    // ---------------------------------------------------------------- scaler (engines never output in the same clock)
    reg        c_stb = 1'b0, c_q = 1'b0;
    reg [3:0]  c_ddc = 0;
    reg [35:0] c_v = 0;
    reg [4:0]  c_sh = 0;
    always @(posedge clk) begin
        c_stb <= e_stb[0] | e_stb[1] | e_stb[2] | e_stb[3] | e_stb[4] | e_stb[5] | e_stb[6] | e_stb[7];
        c_q   <= e_q[0] | e_q[1] | e_q[2] | e_q[3] | e_q[4] | e_q[5] | e_q[6] | e_q[7];
        c_ddc <= e_ddc[0] | e_ddc[1] | e_ddc[2] | e_ddc[3] | e_ddc[4] | e_ddc[5] | e_ddc[6] | e_ddc[7];
        c_v   <= e_v[0] | e_v[1] | e_v[2] | e_v[3] | e_v[4] | e_v[5] | e_v[6] | e_v[7];
    end
    wire [3:0] e_ddc_any = e_ddc[0] | e_ddc[1] | e_ddc[2] | e_ddc[3] | e_ddc[4] | e_ddc[5] | e_ddc[6] | e_ddc[7];
    always @(posedge clk) c_sh <= shf[e_ddc_any];
    // round (+ 2^(sh-1)), then shift and saturate to 17 bits: two clocks
    function signed [16:0] sat17(input signed [36:0] v, input [4:0] sh);
        reg signed [36:0] r;
        begin
            r = v >>> sh;
            sat17 = (r > 37'sd65535) ? 17'sd65535 : (r < -37'sd65536) ? -17'sd65536 : r[16:0];
        end
    endfunction
    reg               r_stb = 1'b0, r_q = 1'b0;
    reg [3:0]         r_ddc = 0;
    reg [4:0]         r_sh = 0;
    reg signed [36:0] r_v = 0;
    reg               s_stb = 1'b0, s_q = 1'b0;
    reg [3:0]         s_ddc = 0;
    reg signed [16:0] s_v = 0, s_i = 0;
    always @(posedge clk) begin
        r_stb <= c_stb; r_q <= c_q; r_ddc <= c_ddc; r_sh <= c_sh;
        r_v <= $signed({c_v[35], c_v}) + ((c_sh == 0) ? 37'sd0 : (37'sd1 <<< (c_sh - 1)));
        s_stb <= r_stb; s_q <= r_q; s_ddc <= r_ddc;
        s_v <= sat17(r_v, r_sh);
    end
    // DDC d goes to FIR copy d % NFIR as its slot d / NFIR (0..3): with NFIR = 4, d[1:0] and d[3:2]
    function [1:0] fir_c(input [3:0] d); fir_c = (NFIR == 4) ? d[1:0] : d % NFIR; endfunction
    function [1:0] fir_j(input [3:0] d); fir_j = (NFIR == 4) ? d[3:2] : d / NFIR; endfunction
    // pair I (first) with Q (next clock)
    reg               f_stb = 1'b0;
    reg [3:0]         f_ddc = 0;
    reg signed [16:0] f_i = 0, f_q = 0;
    reg  [1:0]        f_c = 0, f_j = 0;     // f_ddc's FIR copy and slot (below), registered with it
    always @(posedge clk) begin
        f_stb <= 1'b0;
        if (s_stb && !s_q) s_i <= s_v;
        if (s_stb && s_q) begin
            f_stb <= 1'b1; f_ddc <= s_ddc; f_i <= s_i; f_q <= s_v;
            f_c <= fir_c(s_ddc); f_j <= fir_j(s_ddc);
        end
    end

    // ---------------------------------------------------------------- FIR copies
    wire               fo_stb [0:3];
    wire [1:0]         fo_j   [0:3];
    wire signed [15:0] fo_i [0:3], fo_q [0:3];
    generate for (g = 0; g < NFIR; g = g + 1) begin : FIR
        ko_fir fir_i (
            .clk(clk),
            .rst({dsp_rst16[(3*NFIR+g < 16) ? 3*NFIR+g : 15], dsp_rst16[2*NFIR+g], dsp_rst16[NFIR+g], dsp_rst16[g]}),
            .in_stb(f_stb && ((NFIR == 4) ? f_ddc[1:0] == g : f_c == g)), .in_j((NFIR == 4) ? f_ddc[3:2] : f_j), .in_i(f_i), .in_q(f_q),
            .o_stb(fo_stb[g]), .o_j(fo_j[g]), .o_i(fo_i[g]), .o_q(fo_q[g])
        );
    end endgenerate
    generate for (g = NFIR; g < 4; g = g + 1) begin : FIRZ
        assign fo_stb[g] = 1'b0; assign fo_j[g] = 2'd0; assign fo_i[g] = 16'sd0; assign fo_q[g] = 16'sd0;
    end endgenerate
    // one-deep holding register per copy, lowest copy first
    reg [3:0]  h_v = 0;
    reg [1:0]  h_j [0:3];
    reg [31:0] h_d [0:3];
    reg [1:0]  pk_c;
    always_comb begin
        pk_c = 2'd0;
        if (h_v[3]) pk_c = 2'd3;
        if (h_v[2]) pk_c = 2'd2;
        if (h_v[1]) pk_c = 2'd1;
        if (h_v[0]) pk_c = 2'd0;
    end
    reg               p_stb = 1'b0;
    reg [3:0]         p_tag = 0;
    reg signed [15:0] p_i = 0, p_q = 0;
    always @(posedge clk) begin
        p_stb <= |h_v;
        p_tag <= (NFIR == 4) ? {h_j[pk_c], pk_c} : h_j[pk_c] * NFIR + pk_c;   // the DDC
        p_i   <= h_d[pk_c][31:16];
        p_q   <= h_d[pk_c][15:0];
        for (n = 0; n < 4; n = n + 1) begin
            if (fo_stb[n]) begin h_v[n] <= 1'b1; h_j[n] <= fo_j[n]; h_d[n] <= {fo_i[n], fo_q[n]}; end
            else if (|h_v && pk_c == n) h_v[n] <= 1'b0;
        end
    end

    // ---------------------------------------------------------------- packer, wideband, FIFO
    wire [NDDC*3-1:0] mc_flat;
    generate for (g = 0; g < NDDC; g = g + 1) begin : MC
        assign mc_flat[g*3 +: 3] = mc_r[g];
    end endgenerate
    wire [3:0]  cfg_ra;
    reg  [24:0] cfg_rq = 25'd0;
    always @(posedge clk) cfg_rq <= cfgm[cfg_ra];
    // The stream FIFO: 2048 words with the wideband mode (946 Mbit/s), else 1024 (the DDCs need far less; 4 M9Ks
    // saved). usedw has the extra MSB, so a full FIFO reads as full.
    localparam FAW = (WIDEBAND != 0) ? 11 : 10;
    wire [10:0]  wr_used, rd_used_f;        // 11 bits either way (1024: with the MSB)
    wire         wr_full;
    wire [FAW:0] level;
    generate if (FAW == 11) begin : L2K
        assign level = wr_full ? 12'd2048 : {1'b0, wr_used};
    end else begin : L1K
        assign level = wr_used;
    end endgenerate
    assign rd_used = rd_used_f;
    wire        pk_en, wb_en;
    wire [31:0] pk_d, wb_d;
    ko_pack #(.AW(FAW), .N(NDDC), .SNAP_AW(SNAP_AW)) pack_i (
        .clk(clk), .flush(flush || wb_mode), .reset(dsp_rst),
        .in_stb(p_stb), .in_tag(p_tag), .in_i(p_i), .in_q(p_q),
        .mcs(mc_flat), .cfg_ra(cfg_ra), .cfg_rq(cfg_rq), .ticks(ticks), .level(level),
        .adc(adcpipe[6]), .snap_cfg(snap_cfg),
        .wr_en(pk_en), .wr_data(pk_d), .drop()
    );
    generate if (WIDEBAND != 0) begin : WB
        ko_wb #(.AW(11)) wb_i (
            .clk(clk), .en(wb_mode && !flush), .bcode(wb_bcode), .gain(wb_gain),
            .adc(adcpipe[7]), .ticks(ticks), .level(level),
            .wr_en(wb_en), .wr_data(wb_d)
        );
    end else begin : NOWB
        assign wb_en = 1'b0;
        assign wb_d  = 32'd0;
    end endgenerate

    dcfifo #(
        .intended_device_family("Cyclone IV E"),
        .lpm_numwords(1 << FAW),
        .add_usedw_msb_bit((FAW == 11) ? "OFF" : "ON"),
        .lpm_showahead("ON"),
        .lpm_type("dcfifo"),
        .lpm_width(32),
        .lpm_widthu(11),
        .overflow_checking("ON"),
        .underflow_checking("ON"),
        .rdsync_delaypipe(4),
        .wrsync_delaypipe(4),
        .use_eab("ON")
    ) stream_fifo (
        .aclr(flush),
        .wrclk(clk),
        .wrreq(wb_mode ? wb_en : pk_en),
        .data(wb_mode ? wb_d : pk_d),
        .wrusedw(wr_used),
        .wrfull(wr_full),
        .rdclk(rd_clk),
        .rdreq(rd_req),
        .q(rd_data),
        .rdusedw(rd_used_f),
        .rdempty(rd_empty)
    );
endmodule

`default_nettype wire
