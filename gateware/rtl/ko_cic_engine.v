// ko_cic_engine: the rest of the CIC decimator for two DDCs, with its state in one M9K.
//
// Each DDC's first stage (ko_s1) integrates at the ADC rate; this engine takes its fourth integrator every 50
// clocks and, per rail, runs 12 operations through one adder with the state in block RAM:
//   ops 0..3   first-stage combs (25-bit, modular), then >> 7 to the 18-bit first-stage output
//   ops 4..7   second-stage integrators (36-bit, modular)
//   ops 8..11  second-stage combs, only on every R2-th first-stage sample (the second-stage decimation)
// Total decimation R = 50 * R2 (R2 = 1..20), gain (50^4 / 2^23) * R2^4: the second stage grows by up to 18 bits,
// and 18 + 18 = 36 fits the M9K's width exactly.
//
// Schedule: a 50-clock frame, local time t. DDC A owns t = 0..24, DDC B t = 25..49. In its 25 clocks a DDC's 24
// operations go I0, Q0, I1, Q1, ... Q11 (one per clock; read issued at clock u, result written at u + 1), so the
// I and Q results come out on consecutive clocks: A's at t = 24, 25 and B's at t = 49, 0 (registered outputs).
// With OFFSET = 3 * engine, eight engines never output in the same clock, so their outputs can simply be ORed.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_cic_engine #(
    parameter [5:0] OFFSET = 0,
    parameter [3:0] DDC_A  = 0,
    parameter [3:0] DDC_B  = 1
) (
    input  wire               clk,
    input  wire        [1:0]  rst,          // per DDC (A = bit 0): clear the state, hold off outputs
    input  wire        [1:0]  en,           // per DDC: outputs enabled
    input  wire        [4:0]  r2_a, r2_b,   // second-stage decimation, 1..20
    input  wire signed [24:0] ai, aq, bi, bq, // first-stage fourth integrators
    // output: zero when o_stb is low (for OR-combining)
    output reg                o_stb = 1'b0,
    output reg                o_q = 1'b0,   // 0: I, 1: Q
    output reg         [3:0]  o_ddc = 0,
    output reg  signed [35:0] o_v = 0
);
    // ---- frame time
    reg [5:0] t = (6'd50 - OFFSET) % 6'd50;
    always @(posedge clk) t <= (t == 6'd49) ? 6'd0 : t + 6'd1;
    wire       sel = (t >= 6'd25);
    wire [4:0] u   = sel ? (t - 6'd25) : t[4:0];

    // ---- state RAM: {sel, rail, op[3:0]}
    (* ramstyle = "M9K, no_rw_check" *) reg [35:0] ram [0:63];
    reg  [5:0]  ra = 0, wa = 0;
    reg  [35:0] rq = 0, wd = 0;
    reg         we = 1'b0;
    always @(posedge clk) begin
        if (we) ram[wa] <= wd;
        rq <= ram[ra];
    end

    // ---- second-stage decimation counters (advance once per slot)
    reg [4:0] c2a = 0, c2b = 0;
    reg       dec = 1'b0;                   // this slot's sample completes a second-stage decimation
    reg signed [24:0] hi = 0, hq = 0;       // the slot's first-stage samples
    always @(posedge clk) begin
        if (u == 5'd0) begin
            if (!sel) begin
                hi <= ai; hq <= aq;
                dec <= rst[0] || (c2a + 5'd1 >= r2_a);
                c2a <= (rst[0] || c2a + 5'd1 >= r2_a) ? 5'd0 : c2a + 5'd1;
            end else begin
                hi <= bi; hq <= bq;
                dec <= rst[1] || (c2b + 5'd1 >= r2_b);
                c2b <= (rst[1] || c2b + 5'd1 >= r2_b) ? 5'd0 : c2b + 5'd1;
            end
        end
    end

    // ---- issue (clock u): read the op's state
    wire       iss   = (u < 5'd24);
    wire [3:0] op    = u[4:1];
    wire       rail  = u[0];
    always @(posedge clk) ra <= {sel, rail, op};   // (registered: the RAM sees it the clock after)
    // the RAM's address register is ra, so data comes 2 clocks after issue: pipeline the op twice
    reg        v1 = 1'b0, v2 = 1'b0;
    reg [3:0]  op1 = 0, op2 = 0;
    reg        r1 = 1'b0, r2q = 1'b0, s1 = 1'b0, s2 = 1'b0;
    always @(posedge clk) begin
        v1 <= iss;  op1 <= op;  r1 <= rail;  s1 <= sel;
        v2 <= v1;   op2 <= op1; r2q <= r1;   s2 <= s1;
    end

    // ---- compute (data rq valid with stage 2)
    reg signed [35:0] vi = 0, vq = 0;       // running values per rail
    wire signed [35:0] vr  = r2q ? vq : vi;
    wire signed [35:0] hr  = r2q ? {{11{hq[24]}}, hq} : {{11{hi[24]}}, hi};
    wire signed [35:0] a   = (op2 == 4'd0) ? hr : (op2 == 4'd4) ? (vr >>> 7) : vr;
    wire signed [35:0] d   = rq;
    wire signed [35:0] sum = a + d;
    wire signed [35:0] dif = a - d;
    wire signed [35:0] dif25 = {{11{dif[24]}}, dif[24:0]};
    wire        rs  = s2 ? rst[1] : rst[0];
    wire        ens = s2 ? en[1] : en[0];
    reg signed [35:0] res;
    always_comb begin
        if (op2 < 4'd4)      res = dif25;
        else if (op2 < 4'd8) res = sum;
        else                 res = dif;
    end
    always @(posedge clk) begin
        we <= 1'b0;
        o_stb <= 1'b0; o_q <= 1'b0; o_ddc <= 4'd0; o_v <= 36'sd0;
        if (v2) begin
            if (r2q) vq <= rs ? 36'sd0 : res; else vi <= rs ? 36'sd0 : res;
            wa <= {s2, r2q, op2};
            wd <= rs ? 36'sd0 : (op2 >= 4'd4 && op2 < 4'd8) ? res : a;
            we <= (op2 < 4'd8) || dec || rs;
            if (op2 == 4'd11 && dec && !rs && ens) begin
                o_stb <= 1'b1; o_q <= r2q; o_ddc <= s2 ? DDC_B : DDC_A; o_v <= res;
            end
        end
    end
endmodule

`default_nettype wire
