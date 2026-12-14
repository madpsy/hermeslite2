// ko_wb: wideband mode. The ADC samples themselves, 76.8 MS/s real: 0..38.4 MHz with no digital filter, the whole
// band up to the HL2's analogue anti-alias filter. Scaled to B bits (B = 8, 10, 11 or 12) and bit-packed into 32-bit
// words, in blocks of one datagram each: out = sat_B(round(x * 2^g / 2^(12-B))), x the 12-bit ADC sample, g = 0..7 a
// gain in 6 dB steps (for B < 12, to lift the noise floor clear of the coarser LSB).
//
// Block written to the FIFO per datagram (only if the FIFO has room for all of it, else dropped whole):
//   word 0  tick[31:0] of the block's first sample (ADC clock, 76.8 MHz)
//   word 1  {flags[7:0] (bit 0: blocks were dropped before this one; bit 1: real samples, always 1 here), B[7:0],
//            tick[47:32]}
//   then S sample pairs x[2n], x[2n+1], each B bits, MSB first, packed into 32-bit words: S = 512 pairs (B <= 11) or
//   448 (B = 12), so W = S * 2B / 32 = 256, 320, 352 or 336 words.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_wb #(
    parameter AW = 11
) (
    input  wire               clk,
    input  wire               en,           // wideband mode (low: idle, state cleared)
    input  wire        [1:0]  bcode,        // 0: 11 bits, 1: 10, 2: 8, 3: 12
    input  wire        [2:0]  gain,
    input  wire signed [11:0] adc,
    input  wire        [47:0] ticks,
    input  wire        [AW:0] level,
    output reg                wr_en = 1'b0,
    output reg         [31:0] wr_data = 0
);
    localparam [AW:0] DEPTH = 1 << AW;

    reg p = 1'b0;                           // sample phase: pairs (x[2n], x[2n+1])
    always @(posedge clk) p <= en ? ~p : 1'b0;

    // ---- scale to B bits: round(x * 2^g / 2^(12 - B)), saturate
    wire [4:0] B  = (bcode == 2'd1) ? 5'd10 : (bcode == 2'd2) ? 5'd8 : (bcode == 2'd3) ? 5'd12 : 5'd11;
    wire [2:0] sb = (bcode == 2'd1) ? 3'd2 : (bcode == 2'd2) ? 3'd4 : (bcode == 2'd3) ? 3'd0 : 3'd1;   // 12 - B
    function [11:0] scl(input signed [11:0] x, input [2:0] g, input [2:0] s, input [4:0] b);
        reg signed [19:0] v, mx;
        begin
            v = $signed({{8{x[11]}}, x}) <<< g;
            if (s != 3'd0) v = (v + (20'sd1 <<< (s - 1))) >>> s;
            mx = (20'sd1 <<< (b - 1)) - 1;
            if (v > mx) v = mx;
            if (v < -mx - 1) v = -mx - 1;
            scl = v[11:0];
        end
    endfunction
    reg signed [11:0] r0 = 0, r1 = 0, r2 = 0;
    reg rg = 1'b0;
    always @(posedge clk) begin
        if (!p) r0 <= adc;
        else begin r1 <= r0; r2 <= adc; end
        rg <= en && p;
    end
    reg [11:0] oi_b = 0, oq_b = 0;
    reg g5 = 1'b0;
    always @(posedge clk) begin
        oi_b <= scl(r1, gain, sb, B);
        oq_b <= scl(r2, gain, sb, B);
        g5 <= rg;
    end

    // ---- pack into words, one datagram block at a time
    wire [9:0]  S = (bcode == 2'd3) ? 10'd448 : 10'd512;
    wire [9:0]  W = (bcode == 2'd3) ? 10'd336 : (bcode == 2'd2) ? 10'd256 : (bcode == 2'd1) ? 10'd320 : 10'd352;
    reg  [9:0]  sc = 0;                     // sample index in the block
    reg         keep = 1'b0, dropped = 1'b0, d1 = 1'b0;
    reg  [47:0] t0 = 0;
    reg  [63:0] bb = 0;
    reg  [6:0]  nb = 0;
    reg  [63:0] t64;
    reg  [6:0]  tn;
    reg  [23:0] f;                          // the pair, left-aligned in 24 bits
    reg  room = 1'b0;
    always @(posedge clk) room <= (level + {{(AW-9){1'b0}}, W} + 12'd24 <= DEPTH);
    always @(posedge clk) begin
        wr_en <= 1'b0;
        d1 <= 1'b0;
        if (!en) begin
            sc <= 0; nb <= 0; bb <= 0; keep <= 1'b0; dropped <= 1'b0;
        end else if (g5) begin
            if (sc == 10'd0) begin
                keep <= room;
                if (room) begin
                    wr_en <= 1'b1; wr_data <= ticks[31:0]; d1 <= 1'b1; t0 <= ticks;
                end else dropped <= 1'b1;
            end
            sc <= (sc == S - 10'd1) ? 10'd0 : sc + 10'd1;
            case (B)
                5'd8:    f = {oi_b[7:0], oq_b[7:0], 8'd0};
                5'd10:   f = {oi_b[9:0], oq_b[9:0], 4'd0};
                5'd12:   f = {oi_b, oq_b};
                default: f = {oi_b[10:0], oq_b[10:0], 2'd0};
            endcase
            t64 = bb | ({f, 40'd0} >> {nb[6:1], 1'b0});     // nb is always even
            tn  = nb + {1'b0, B, 1'b0};
            if (tn >= 7'd32) begin
                if (sc == 10'd0 ? room : keep) begin wr_en <= 1'b1; wr_data <= t64[63:32]; end
                bb <= t64 << 32; nb <= tn - 7'd32;
            end else begin
                bb <= t64; nb <= tn;
            end
        end
        if (d1) begin                           // second descriptor word (no sample this clock)
            wr_en <= 1'b1;
            wr_data <= {6'd0, 1'b1, dropped, 3'd0, B, t0[47:32]};
            dropped <= 1'b0;
        end
    end
endmodule

`default_nettype wire
