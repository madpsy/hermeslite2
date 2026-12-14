// ko_mixtx: the TX upconverter. Replaces the stock cpl_cordic (19 CORDIC stages, ~1,700 LE) with the sincos NCO the
// receivers use (CALCTYPE 5) and two multipliers, at the stock gain and the stock I/Q assignment:
//
//   stock:  tx_i = y2_i, tx_q = y2_r ("reversed to give the correct sideband"); X = CORDIC rotation of tx_i + j tx_q
//           by the NCO phase, gain 1.64676 x 2^5, rounded to its top 16 bits (/2^7); DAC = X >>> 2, 12 bits
//           => DAC = 0.102923 (y2_i cos p - y2_r sin p), p = 2 pi phase / 2^32, phase += freq (0: phase reset)
//   here:   a = y2_i K / 2^13, b = y2_r K / 2^13 (K = 26981 = 0.102923 x 2^18), DAC = (a cos - b sin) / 2^22 with
//           cos, sin in 18 bits (2^17 = 1), rounded once, saturated to 12 bits (stock wraps there).
// Compared in simulation with the stock CORDIC. The NCO's phase reaches the multipliers a few clocks later
// than the stock CORDIC's does relative to the data: a constant carrier phase offset, nothing else.
//
// Copyright (c) 2026 madpsy. GPL v3 or later. Behaviour from the Hermes-Lite 2 TX path (radio.v, cpl_cordic.v).

`default_nettype none

(* multstyle = "dsp" *)
module ko_mixtx (
    input  wire               clock,
    input  wire               rst,          // phase reset (VNA: with the locked DDC's)
    input  wire        [31:0] freq,         // phase increment, f / 76.8 MHz x 2^32
    input  wire signed [15:0] y2_r,         // the CIC's outputs (host I)
    input  wire signed [15:0] y2_i,         //                   (host Q)
    output reg  signed [11:0] dac = 12'sd0
);
    localparam signed [16:0] K = 17'sd26981;

    reg [31:0] phase = 32'd0;
    always @(posedge clock) phase <= (rst || freq == 32'd0) ? 32'd0 : phase + freq;

    wire [18:0] s, c;                       // sign-magnitude
    sincos #(.CALCTYPE(5)) sincos_i (.clk(clock), .angle(phase[31:12]), .sin(s), .cos(c));
    wire [18:0] sn = {s[18], ~s[17:0]} + 19'd1, cn = {c[18], ~c[17:0]} + 19'd1;
    reg  signed [17:0] sq = 0, cq = 0;      // as mixtx1: +-2^17 full scale
    always @(posedge clock) begin
        sq <= s[18] ? sn[18:1] : s[18:1];
        cq <= c[18] ? cn[18:1] : c[18:1];
    end

    reg signed [32:0] pa = 0, pb = 0;
    reg signed [17:0] a = 0, b = 0;
    reg signed [35:0] ma = 0, mb = 0;
    reg signed [36:0] d = 0;
    wire signed [36:0] dr = d + 37'sd2097152;        // + 2^21: round at 2^22
    wire signed [14:0] q = dr[36:22];
    always @(posedge clock) begin
        pa <= y2_i * K;
        pb <= y2_r * K;
        a  <= pa[30:13] + {17'd0, pa[12]};  // rounded: a truncation's DC bias would become a carrier
        b  <= pb[30:13] + {17'd0, pb[12]};
        ma <= a * cq;
        mb <= b * sq;
        d  <= ma - mb;
        dac <= (q > 15'sd2047) ? 12'sd2047 : (q < -15'sd2048) ? -12'sd2048 : q[11:0];
    end
endmodule

`default_nettype wire
