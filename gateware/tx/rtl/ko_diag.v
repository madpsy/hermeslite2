// Start-up and clock diagnostics (gateware/tx/protocol.md, discovery): saturating 4-bit counts of events that can
// upset the design, kept from power-up. Clocked by the AD9866's 76.8 MHz pin itself (not a PLL output), so it counts
// on through either PLL losing lock. Each count leaves Gray-coded: whoever samples it, in any clock, reads a count
// that was (one bit changes at a time).
// It also measures the clock pin's frequency against the Ethernet PHY's own crystal (clk_ref, 125 MHz): the pin's
// clocks in 2^20 of clk_ref's (8.39 ms), 644,245 at 76.8 MHz (one count: 1.6 ppm, the crystals' tolerances aside).
`default_nettype none
module ko_diag (
    input  wire        clk,                 // rffe_ad9866_clk76p8
    input  wire        eth_locked,          // the Ethernet PLL's lock
    input  wire        ad_locked,           // the AD9866 PLL's lock
    input  wire        speed_sel,           // the Ethernet clocks' 1 Gb/s select
    input  wire        link,                // the PHY's link
    input  wire        defer_tgl,           // an AD9866 TX gain waited for the SPI
    input  wire        init_tgl,            // an AD9866 start-up sequence began
    input  wire        clk_ref,             // 125 MHz from the PHY's crystal (the Ethernet PLL)
    output reg         ck_tgl = 1'b0,       // toggles when the AD9866 PLL loses lock (for ko_tx)
    output reg  [23:0] fq_g = 24'd0,        // Gray: the clock pin's clocks in 2^20 of clk_ref's
    output reg  [23:0] diag_g = 24'd0       // Gray: [23:20] Ethernet PLL lock losses, [19:16] AD9866 PLL lock losses,
                                            // [15:12] speed changes, [11:8] link drops, [7:4] TX gain waits,
                                            // [3:0] AD9866 start-up sequences
);
    reg [5:0] s1 = 6'd0, s2 = 6'd0, s3 = 6'd0;
    always @(posedge clk) begin
        s1 <= {eth_locked, ad_locked, speed_sel, link, defer_tgl, init_tgl};
        s2 <= s1; s3 <= s2;
    end
    // events: a lock or the link lost (falls); the speed select or a toggle changing
    wire [5:0] ev = {s3[5] & ~s2[5], s3[4] & ~s2[4], s3[3] ^ s2[3], s3[2] & ~s2[2], s3[1] ^ s2[1], s3[0] ^ s2[0]};
    reg  [3:0] n [0:5];
    integer i;
    initial for (i = 0; i < 6; i = i + 1) n[i] = 4'd0;
    always @(posedge clk) begin
        if (ev[4]) ck_tgl <= ~ck_tgl;
        for (i = 0; i < 6; i = i + 1)
            if (ev[5 - i] && n[i] != 4'hf) n[i] <= n[i] + 4'd1;
        for (i = 0; i < 6; i = i + 1)
            diag_g[23 - 4 * i -: 4] <= n[i] ^ (n[i] >> 1);
    end

    // ---- frequency: a toggle every 2^20 clk_ref clocks; the pin's clocks between toggles
    reg [19:0] rc = 20'd0;
    reg        rt = 1'b0;
    always @(posedge clk_ref) begin
        rc <= rc + 20'd1;
        if (&rc) rt <= ~rt;
    end
    reg [2:0]  t = 3'd0;
    reg [23:0] cnt = 24'd0;
    always @(posedge clk) begin
        t <= {t[1:0], rt};
        if (t[2] ^ t[1]) begin
            fq_g <= cnt ^ (cnt >> 1);
            cnt  <= 24'd1;
        end else if (cnt != 24'hffffff) cnt <= cnt + 24'd1;
    end
endmodule
`default_nettype wire
