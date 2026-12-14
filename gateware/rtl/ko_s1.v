// ko_s1: first-stage CIC integrators of one DDC (N = 4, decimation 50, Hogenauer-pruned).
//
// Full precision would be 18 + 4*log2(50) = 41 bits. Pruned for an 18-bit output: the integrators keep bits
// [40:2], [40:7], [40:12] and [40:16] of the full-precision value. The decimation (sampling i4 every 50 clocks)
// and the four combs happen in the shared CIC engine (ko_cic_engine), which takes i4 (25 bits) and finally keeps
// bits [40:23]: an 18-bit output, gain 50^4 / 2^23 = 0.745.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_s1 (
    input  wire               clk,
    input  wire               rst,
    input  wire signed [17:0] xi, xq,       // mixer output
    output wire signed [24:0] oi, oq        // fourth integrator (bits [40:16])
);
    reg signed [38:0] i1i = 0, i1q = 0;
    reg signed [33:0] i2i = 0, i2q = 0;
    reg signed [28:0] i3i = 0, i3q = 0;
    reg signed [24:0] i4i = 0, i4q = 0;
    always @(posedge clk) begin
        if (rst) begin
            i1i <= 0; i2i <= 0; i3i <= 0; i4i <= 0;
            i1q <= 0; i2q <= 0; i3q <= 0; i4q <= 0;
        end else begin
            i1i <= i1i + (xi >>> 2);
            i2i <= i2i + (i1i >>> 5);
            i3i <= i3i + (i2i >>> 5);
            i4i <= i4i + (i3i >>> 4);
            i1q <= i1q + (xq >>> 2);
            i2q <= i2q + (i1q >>> 5);
            i3q <= i3q + (i2q >>> 5);
            i4q <= i4q + (i3q >>> 4);
        end
    end
    assign oi = i4i;
    assign oq = i4q;
endmodule

`default_nettype wire
