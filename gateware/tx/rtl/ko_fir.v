// ko_fir: one shared decimate-by-2 FIR (40 taps, symmetric, CIC4 droop compensation) for up to 4 DDCs.
//
// Each DDC's last 64 input samples live in a ring in block RAM, address {j, pos[5:0]} (j = the DDC's slot in this
// copy). The RAM is held twice so that a symmetric pair x[n-k] + x[n-39+k] is read in one clock: one output takes
// 20 clocks (two multipliers: I and Q), back to back, so a copy gives up to 3.84 M outputs/s, enough for four
// DDCs at 768 kHz (80 % busy). After a DDC's reset, taps older than its first sample count as zero (fill count).
// Output: round(sum / 2^18) saturated to 16 bits, i.e. unity gain from a 17-bit input to a 16-bit output scale.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

(* multstyle = "dsp" *)
module ko_fir (
    input  wire               clk,
    input  wire        [3:0]  rst,          // per slot: reset (phase, fill)
    input  wire               in_stb,
    input  wire        [1:0]  in_j,
    input  wire signed [16:0] in_i, in_q,
    output reg                o_stb = 1'b0,
    output reg         [1:0]  o_j = 0,
    output reg  signed [15:0] o_i = 0, o_q = 0
);
    // ---- delay line (two identical copies)
    (* ramstyle = "M9K, no_rw_check" *) reg [33:0] ra_mem [0:255];
    (* ramstyle = "M9K, no_rw_check" *) reg [33:0] rb_mem [0:255];
    reg  [7:0]  waddr = 0, aa = 0, ab = 0;
    reg  [33:0] wdata = 0, qa = 0, qb = 0;
    reg         we = 1'b0;
    always @(posedge clk) begin
        if (we) begin ra_mem[waddr] <= wdata; rb_mem[waddr] <= wdata; end
        qa <= ra_mem[aa];
        qb <= rb_mem[ab];
    end

    // ---- per-slot write side
    reg [5:0] wp   [0:3];
    reg [5:0] fill [0:3];                   // samples since reset, saturating at 40
    reg [3:0] ph = 0;                       // decimation phase
    reg [3:0] pend = 0;                     // an output is due
    reg [5:0] base [0:3];                   // its newest sample
    integer n;
    initial for (n = 0; n < 4; n = n + 1) begin wp[n] = 0; fill[n] = 0; base[n] = 0; end
    wire [3:0] pend_clr;
    always @(posedge clk) begin
        we <= 1'b0;
        if (in_stb && !rst[in_j]) begin
            waddr <= {in_j, wp[in_j]};
            wdata <= {in_i, in_q};
            we    <= 1'b1;
            wp[in_j] <= wp[in_j] + 6'd1;
            if (fill[in_j] != 6'd40) fill[in_j] <= fill[in_j] + 6'd1;
            ph[in_j] <= ~ph[in_j];
            if (ph[in_j]) base[in_j] <= wp[in_j];
        end
        for (n = 0; n < 4; n = n + 1)
            if (rst[n]) begin wp[n] <= 0; fill[n] <= 0; ph[n] <= 1'b0; end
    end
    // the output request is raised the clock after the write (the sample is in RAM by the time it is read)
    reg       req_v = 1'b0;
    reg [1:0] req_j = 0;
    always @(posedge clk) begin
        req_v <= in_stb && !rst[in_j] && ph[in_j];
        req_j <= in_j;
        pend  <= (pend | ((req_v && !rst[req_j]) ? (4'd1 << req_j) : 4'd0)) & ~pend_clr & ~rst;
    end

    // ---- MAC sequencer
    reg        busy = 1'b0;
    reg [4:0]  k = 0;
    reg [1:0]  cj = 0;
    reg [5:0]  cb = 0, cf = 0;
    reg [1:0]  pick;
    reg        pick_v;
    always_comb begin
        pick_v = |pend; pick = 2'd0;
        if (pend[3]) pick = 2'd3;
        if (pend[2]) pick = 2'd2;
        if (pend[1]) pick = 2'd1;
        if (pend[0]) pick = 2'd0;
    end
    wire start = pick_v && (!busy || k == 5'd19);
    assign pend_clr = start ? (4'd1 << pick) : 4'd0;

    // stage 0: addresses + tap validity
    reg       s1_v = 1'b0, s1_first = 1'b0, s1_last = 1'b0, s1_va = 1'b0, s1_vb = 1'b0;
    reg [1:0] s1_j = 0;
    reg [4:0] s1_k = 0;
    wire [4:0] kk = start ? 5'd0 : k + 5'd1;
    wire [5:0] bb = start ? base[pick] : cb;
    wire [5:0] ff = start ? fill[pick] : cf;
    wire [1:0] jj = start ? pick : cj;
    always @(posedge clk) begin
        s1_v <= 1'b0;
        if (start) begin
            busy <= 1'b1; k <= 5'd0; cj <= pick; cb <= base[pick]; cf <= fill[pick];
        end else if (busy) begin
            if (k == 5'd19) busy <= 1'b0; else k <= k + 5'd1;
        end
        if (start || (busy && k != 5'd19)) begin
            aa <= {jj, bb - {1'b0, kk}};
            ab <= {jj, bb - (6'd39 - {1'b0, kk})};
            s1_v <= 1'b1; s1_first <= (kk == 5'd0); s1_last <= (kk == 5'd19);
            s1_va <= ({1'b0, kk} < ff); s1_vb <= ((6'd39 - {1'b0, kk}) < ff);
            s1_j <= jj; s1_k <= kk;
        end
    end

    // coefficient ROM (registered, aligned with the RAM data)
    reg signed [17:0] c, cr = 0;
    always_comb begin
        case (s1_k)
`include "ko_fir_coefs.vh"
            default: c = 18'sd0;
        endcase
    end
    reg s2_v = 1'b0, s2_first = 1'b0, s2_last = 1'b0, s2_va = 1'b0, s2_vb = 1'b0;
    reg [1:0] s2_j = 0;
    always @(posedge clk) begin
        s2_v <= s1_v; s2_first <= s1_first; s2_last <= s1_last; s2_va <= s1_va; s2_vb <= s1_vb; s2_j <= s1_j;
        cr <= c;
    end
    // stage 3: pre-add
    reg signed [17:0] pi = 0, pq = 0, c3 = 0;
    reg s3_v = 1'b0, s3_first = 1'b0, s3_last = 1'b0;
    reg [1:0] s3_j = 0;
    wire signed [16:0] ai = s2_va ? qa[33:17] : 17'sd0, aq = s2_va ? qa[16:0] : 17'sd0;
    wire signed [16:0] bi = s2_vb ? qb[33:17] : 17'sd0, bq = s2_vb ? qb[16:0] : 17'sd0;
    always @(posedge clk) begin
        pi <= ai + bi; pq <= aq + bq; c3 <= cr;
        s3_v <= s2_v; s3_first <= s2_first; s3_last <= s2_last; s3_j <= s2_j;
    end
    // stage 4: multiply
    reg signed [35:0] mi = 0, mq = 0;
    reg s4_v = 1'b0, s4_first = 1'b0, s4_last = 1'b0;
    reg [1:0] s4_j = 0;
    always @(posedge clk) begin
        mi <= pi * c3; mq <= pq * c3;
        s4_v <= s3_v; s4_first <= s3_first; s4_last <= s3_last; s4_j <= s3_j;
    end
    // stage 5: accumulate
    reg signed [39:0] acci = 0, accq = 0;
    reg s5_done = 1'b0;
    reg [1:0] s5_j = 0;
    always @(posedge clk) begin
        s5_done <= 1'b0;
        if (s4_v) begin
            acci <= (s4_first ? 40'sd0 : acci) + mi;
            accq <= (s4_first ? 40'sd0 : accq) + mq;
            s5_done <= s4_last; s5_j <= s4_j;
        end
    end
    // stage 6: round, saturate
    function signed [15:0] sat16(input signed [39:0] x);
        reg signed [39:0] r;
        begin
            r = (x + 40'sd131072) >>> 18;
            sat16 = (r > 40'sd32767) ? 16'sd32767 : (r < -40'sd32768) ? -16'sd32768 : r[15:0];
        end
    endfunction
    always @(posedge clk) begin
        o_stb <= s5_done && !rst[s5_j];
        o_j <= s5_j;
        o_i <= sat16(acci);
        o_q <= sat16(accq);
    end
endmodule

`default_nettype wire
