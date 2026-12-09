// ko_txring: the TX sample ring, 2048 x 32 bits ({I, Q}), true dual-port with two clocks (Quartus' dual-clock
// true dual-port template): port A written by ko_txin (Ethernet receive clock) at the samples' positions, port B
// read by ko_tx (ADC clock), which writes zero behind its reads, so a position never written reads as zero (gaps).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_txring (
    input  wire        clk_a,
    input  wire        we_a,
    input  wire [10:0] addr_a,
    input  wire [31:0] d_a,
    input  wire        clk_b,
    input  wire        we_b,                // write zero
    input  wire [10:0] addr_b,
    output reg  [31:0] q_b = 32'd0
);
    (* ramstyle = "M9K, no_rw_check" *) reg [31:0] ram [0:2047];
    integer i;
    initial for (i = 0; i < 2048; i = i + 1) ram[i] = 32'd0;
    always @(posedge clk_a) if (we_a) ram[addr_a] <= d_a;
    always @(posedge clk_b) begin
        if (we_b) ram[addr_b] <= 32'd0;
        q_b <= ram[addr_b];
    end
endmodule

`default_nettype wire
