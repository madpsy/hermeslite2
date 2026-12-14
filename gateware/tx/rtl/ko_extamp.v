// ko_extamp: the stock extamp (external amplifier band data: the Elecraft "FA" VFO A command, 9600 baud, by
// Takashi Komatsumoto, JI1UDD) with a smaller datapath and the same output, bit for bit and clock for clock
// (checked in simulation against the stock module):
//   - the frequency goes straight into the converter's shift register (no separate copy);
//   - the digits leave the BCD register by shifting, and a byte case replaces the 112-bit command vector.
// The sequencing is stock: a command when the frequency changes (re-checked after each one), sent again after a
// command if PTT was seen while idle.
//
// Copyright (c) 2026 madpsy. GPL v2 or later (as extamp).

`timescale 1 ns/100 ps
`default_nettype none

module ko_extamp (
    input  wire        clk,                 // 2.5 MHz
    input  wire [31:0] freq,                // less than 100,000,000 Hz
    input  wire        ptt,
    output wire        uart_txd
);
    localparam CLKFREQ  = 2500000;
    localparam BAUDRATE = 9600;

    // ---- baud rate, 1-byte transmitter (stock)
    reg       uart_tx_start = 1'b0;
    reg [8:0] uart_br_cnt = 9'd0;
    wire      uart_shift = (uart_br_cnt == 9'd0);
    always @(posedge clk)
        if (uart_tx_start | uart_shift) uart_br_cnt <= (CLKFREQ / BAUDRATE) - 1;
        else uart_br_cnt <= uart_br_cnt - 1'b1;

    reg [7:0] uart_tx_data = 8'd0;
    reg [8:0] uart_shift_reg = 9'd1;
    reg [3:0] uart_shift_cnt = 4'd0;
    wire      uart_shift_end = (uart_shift_cnt == 4'd0);
    always @(posedge clk) begin
        if (uart_tx_start) begin
            uart_shift_cnt <= 4'd9;
            uart_shift_reg <= {uart_tx_data, 1'b0};
        end else if (uart_shift & !uart_shift_end) begin
            uart_shift_cnt <= uart_shift_cnt - 1'b1;
            uart_shift_reg <= {1'b1, uart_shift_reg[8:1]};
        end
    end
    assign uart_txd = ~uart_shift_reg[0];
    wire uart_tx_end = uart_shift_end & uart_shift;

    // ---- sequencer and binary -> BCD (stock timing)
    reg        cv_start = 1'b0;
    reg [31:0] bcd = 32'd0, bin = 32'd0;
    reg [6:0]  cvcnt = 7'd0;
    wire       cv_end = (cvcnt == 7'd65);
    reg        cmd_pending = 1'b0;
    reg [31:0] freq_prev = 32'd0;
    always @(posedge clk) if (!cmd_pending) freq_prev <= freq;
    wire       cmd_start = (freq_prev != freq);
    reg [3:0]  cmd_cnt = 4'd0;
    reg        detect_ptt = 1'b0, cmd_start_2nd = 1'b0;
    reg        nxt;                         // load the next command byte in this clock

    // the command byte cmd_cnt - 1: "FA000", eight digits, ";"
    function [7:0] cbyte(input [3:0] n, input [3:0] digit);
        case (n)
            4'd1: cbyte = 8'h46;
            4'd2: cbyte = 8'h41;
            4'd3, 4'd4, 4'd5: cbyte = 8'h30;
            4'd14: cbyte = 8'h3b;
            default: cbyte = {4'h3, digit};
        endcase
    endfunction

    always @(posedge clk) begin
        nxt = 1'b0;
        if (cmd_cnt == 4'd0) begin
            cmd_pending <= 1'b0;
            if (ptt) detect_ptt <= 1'b1;
            if (cmd_start | cmd_start_2nd) begin
                cmd_start_2nd <= 1'b0;
                bin <= freq;                // (stock: freq_bin <= freq, and bin <= freq_bin as the conversion starts)
                cv_start <= 1'b1;
                cmd_cnt <= cmd_cnt + 1'b1;
            end
        end else if (cmd_cnt == 4'd1) begin
            cmd_pending <= 1'b1;
            if (cv_end) begin
                cv_start <= 1'b0;
                nxt = 1'b1;
            end
        end else begin
            if (uart_tx_end) begin
                if (cmd_cnt == 4'd15) begin
                    cmd_cnt <= 4'd0;
                    if (detect_ptt) begin cmd_start_2nd <= 1'b1; detect_ptt <= 1'b0; end
                end else nxt = 1'b1;
            end else uart_tx_start <= 1'b0;
        end
        if (nxt) begin
            uart_tx_data <= cbyte(cmd_cnt, bcd[31:28]);
            uart_tx_start <= 1'b1;
            cmd_cnt <= cmd_cnt + 1'b1;
        end

        // binary -> BCD: 32 shifts, each after an add-3 pass (stock); then the digits shift out as they are sent
        if (cvcnt == 7'd0) begin
            if (cv_start && cmd_cnt == 4'd1) begin cvcnt <= 7'd1; bcd <= 32'd0; end
        end else if (cv_end) cvcnt <= 7'd0;
        else begin
            if (cvcnt[0]) begin
                if (bcd[31:28] >= 4'd5) bcd[31:28] <= bcd[31:28] + 4'd3;
                if (bcd[27:24] >= 4'd5) bcd[27:24] <= bcd[27:24] + 4'd3;
                if (bcd[23:20] >= 4'd5) bcd[23:20] <= bcd[23:20] + 4'd3;
                if (bcd[19:16] >= 4'd5) bcd[19:16] <= bcd[19:16] + 4'd3;
                if (bcd[15:12] >= 4'd5) bcd[15:12] <= bcd[15:12] + 4'd3;
                if (bcd[11:8]  >= 4'd5) bcd[11:8]  <= bcd[11:8]  + 4'd3;
                if (bcd[7:4]   >= 4'd5) bcd[7:4]   <= bcd[7:4]   + 4'd3;
                if (bcd[3:0]   >= 4'd5) bcd[3:0]   <= bcd[3:0]   + 4'd3;
            end else {bcd, bin} <= {bcd[30:0], bin, 1'b0};
            cvcnt <= cvcnt + 1'd1;
        end
        if (nxt && cmd_cnt >= 4'd6 && cmd_cnt <= 4'd13) bcd <= {bcd[27:0], 4'd0};
    end
endmodule

`default_nettype wire
