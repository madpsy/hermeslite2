// ko_cicint: 5-stage CIC interpolator, bit-exact with the stock CicInterpM5 (clock_en = 1), in about half the logic.
//
// The stock module keeps every comb and integrator at the full IBITS + GBITS width, and runs its ten comb
// subtractions (5 stages x I/Q) in parallel once per R clocks. Here:
//   - the comb runs serially in the R - 1 idle clocks after each input sample, one subtractor for both channels,
//     its state (the last two samples' comb values) in a small RAM. The comb values are exact at their natural
//     widths (stage k: IBITS + k bits), so nothing is rounded.
//   - each integrator is as wide as its own range: integrator j (1..5) of an interpolator with zero-stuffed input
//     holds at most 2^(IBITS-1) * 2^(5-j) * R^(j-1) in magnitude, so IBITS + (5 - j) + ceil((j - 1) log2 R) bits
//     carry it exactly; the last keeps the stock width (it may wrap exactly as the stock one does).
// The output, and req, match the stock module's on every clock (checked in simulation).
//
// clr zeroes the integrators. The interpolator's integrators never forget: one wrong value (a clock glitch, an upset)
// would offset or wreck every later output until the FPGA is loaded again. ko_tx clears them while its chain is idle,
// when they are exactly 0 anyway (the CIC's impulse response is finite), so a wrong value lasts to the end of that
// transmission at most and the output is otherwise unchanged.
//
// The comb, in sample terms: with c_k(n) the value of stage k after input sample n (c_0(n) = x(n)),
// c_k(n) = c_{k-1}(n-1) - c_{k-1}(n-2), and the integrators' input in the clock after sample n is
// c_4(n-1) - c_4(n-2) (the stock pipeline's x5).
//
// Copyright (c) 2026 madpsy. GPL v3 or later. Behaviour from the stock CicInterpM5 (Hermes-Lite 2).

`default_nettype none

module ko_cicint #(
    parameter RRRR  = 200,                  // interpolation, 43..511
    parameter IBITS = 20,
    parameter OBITS = 16,
    parameter GBITS = 30                    // as stock: the output is the top OBITS of IBITS + GBITS bits
) (
    input  wire                    clock,
    input  wire                    sync,    // restart the sample timing (only with all-zero state: idle)
    input  wire                    clr,     // zero the integrators (only while they are 0 anyway: idle)
    output reg                     req = 1'b0,   // the input sample is taken in this clock's previous one
    input  wire signed [IBITS-1:0] x_real,
    input  wire signed [IBITS-1:0] x_imag,
    output wire signed [OBITS-1:0] y_real,
    output wire signed [OBITS-1:0] y_imag
);
    localparam CBITS = IBITS + GBITS;
    localparam CW    = IBITS + 4;           // comb values (stage 4 is the widest)
    // integrator widths, capped at CBITS
    function integer clog2r(input integer k);   // ceil(k * log2(RRRR)), in 64 bits (200^4 > 2^31)
        reg [63:0] t, p;
        integer i, b;
        begin
            t = 1; for (i = 0; i < k; i = i + 1) t = t * RRRR;
            p = 1; b = 0; while (p < t) begin p = p << 1; b = b + 1; end
            clog2r = b;
        end
    endfunction
    function integer iw(input integer j);
        integer w;
        begin w = IBITS + (5 - j) + clog2r(j - 1); iw = (w > CBITS || j == 5) ? CBITS : w; end
    endfunction
    localparam W1 = iw(1), W2 = iw(2), W3 = iw(3), W4 = iw(4), W5 = iw(5);

    // ---------------------------------------------------------------- input timing (as stock)
    reg [8:0] counter = 9'd0;
    wire      ev = (counter == RRRR - 1);   // take a sample
    always @(posedge clock) begin
        counter <= (ev || sync) ? 9'd0 : counter + 9'd1;
        req     <= ev && !sync;
    end

    // ---------------------------------------------------------------- comb state RAM
    // address {bank, ch, k}: bank n % 2 holds c_k(n) for k = 0..4 (k = 5..7 unused), ch 0 = real, 1 = imag.
    // One copy (one M9K): a subtraction's two operands are read on consecutive clocks.
    (* ramstyle = "M9K, no_rw_check" *) reg signed [CW-1:0] cm [0:31];
    integer a;
    initial for (a = 0; a < 32; a = a + 1) cm[a] = 0;
    reg  [4:0]          ra = 5'd0, wa = 5'd0;
    reg signed [CW-1:0] q = 0, qa = 0, wd = 0;
    reg                 we = 1'b0;
    always @(posedge clock) begin
        if (we) cm[wa] <= wd;
        q <= cm[ra];
    end

    // ---------------------------------------------------------------- comb sequencer
    // After sample n (bank b = n % 2; bank ~b holds sample n-1's values, bank b still sample n-2's), per channel:
    //   k = 4..1: c_k(n) = c_{k-1}(n-1) - c_{k-1}(n-2): reads [~b, k-1] and [b, k-1], writes [b, k]
    //             (k goes down, so [b, k-1] still holds n-2 when it is read)
    //   k = 0:    c_0(n) = x(n) -> [b, 0]  (after k = 1, which needed c_0(n-2))
    //   k = 5:    o = c_4(n) - c_4(n-1) = [b, 4] - [~b, 4]: the integrators' input after the next sample
    // A subtraction takes 4 clocks (address a, address b, a arrives, b arrives and the result): 2 x (4 x 4 + 1 + 4)
    // = 42 clocks, so RRRR >= 43.
    reg              bank = 1'b0;           // n % 2 for the latest sample
    reg signed [IBITS-1:0] xr = 0, xi = 0;  // the sample, until written
    reg              busy = 1'b0;
    reg              s_ch = 1'b0;
    reg  [2:0]       s_k = 3'd4;
    reg  [1:0]       s_ph = 2'd0;
    reg signed [CW:0]   o_r = 0, o_i = 0;   // c_4(n) - c_4(n-1), for the next sample
    always @(posedge clock) begin
        we <= 1'b0;
        if (ev) begin
            bank <= ~bank;
            xr <= x_real; xi <= x_imag;
            busy <= 1'b1; s_ch <= 1'b0; s_k <= 3'd4; s_ph <= 2'd0;
        end else if (busy) begin
            if (s_k == 3'd0) begin
                we <= 1'b1; wa <= {bank, s_ch, 3'd0};
                wd <= s_ch ? {{(CW-IBITS){xi[IBITS-1]}}, xi} : {{(CW-IBITS){xr[IBITS-1]}}, xr};
                s_k <= 3'd5;
            end else case (s_ph)
                2'd0: begin
                    ra <= (s_k == 3'd5) ? {bank, s_ch, 3'd4} : {~bank, s_ch, s_k - 3'd1};
                    s_ph <= 2'd1;
                end
                2'd1: begin
                    ra <= (s_k == 3'd5) ? {~bank, s_ch, 3'd4} : {bank, s_ch, s_k - 3'd1};
                    s_ph <= 2'd2;
                end
                2'd2: begin qa <= q; s_ph <= 2'd3; end     // operand a; b arrives next
                default: begin
                    s_ph <= 2'd0;
                    if (s_k == 3'd5) begin
                        if (s_ch) o_i <= qa - q; else o_r <= qa - q;
                        if (s_ch) busy <= 1'b0; else begin s_ch <= 1'b1; s_k <= 3'd4; end
                    end else begin
                        we <= 1'b1; wa <= {bank, s_ch, s_k}; wd <= qa - q;
                        s_k <= s_k - 3'd1;
                    end
                end
            endcase
        end
    end

    // ---------------------------------------------------------------- integrators (every clock, as stock)
    reg signed [W1-1:0] y1 = 0, s1 = 0;
    reg signed [W2-1:0] y2 = 0, s2 = 0;
    reg signed [W3-1:0] y3 = 0, s3 = 0;
    reg signed [W4-1:0] y4 = 0, s4 = 0;
    reg signed [W5-1:0] y5 = 0, s5 = 0;
    always @(posedge clock) begin
        if (clr) begin
            y1 <= 0; y2 <= 0; y3 <= 0; y4 <= 0; y5 <= 0;
            s1 <= 0; s2 <= 0; s3 <= 0; s4 <= 0; s5 <= 0;
        end else begin
            // the stock x5 / q5: the comb's output in the clock after a sample (req), else 0
            y1 <= y1 + (req ? o_r : 1'sb0); y2 <= y2 + y1; y3 <= y3 + y2; y4 <= y4 + y3; y5 <= y5 + y4;
            s1 <= s1 + (req ? o_i : 1'sb0); s2 <= s2 + s1; s3 <= s3 + s2; s4 <= s4 + s3; s5 <= s5 + s4;
        end
    end
    assign y_real = y5[CBITS-1 -: OBITS] + y5[(CBITS-1)-OBITS];
    assign y_imag = s5[CBITS-1 -: OBITS] + s5[(CBITS-1)-OBITS];
endmodule

`default_nettype wire
