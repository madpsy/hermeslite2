// Testbench: ko_radio from ADC samples to the stream FIFO's words (written to a file for tools/kodecode.py).
`timescale 1ns/1ps
module tb_radio;
    reg clk = 0, clk_2x = 0, rd_clk = 0;
    always #3.2552 clk_2x = ~clk_2x;                 // 153.6 MHz
    always @(posedge clk_2x) clk <= ~clk;            // 76.8 MHz
    always #4 rd_clk = ~rd_clk;                      // 125 MHz
    reg run = 0;
    reg [11:0] adc = 0;
    reg [5:0]  cmd_addr = 0;
    reg [31:0] cmd_data = 0;
    reg        cmd_rqst = 0;
    wire [31:0] rd_data; wire [10:0] rd_used; wire rd_empty; wire wb_mode;
    reg rd_req = 0;
    ko_radio #(.WIDEBAND(1)) dut (.clk(clk), .clk_2x(clk_2x), .run(run), .rx_data(adc), .cmd_addr(cmd_addr),
        .cmd_data(cmd_data), .cmd_rqst(cmd_rqst), .rd_clk(rd_clk), .rd_req(rd_req), .rd_data(rd_data),
        .rd_used(rd_used), .rd_empty(rd_empty), .wb_mode(wb_mode));

    // ADC: two tones (amplitudes and frequencies from plusargs) + a little noise; mode 2: impulses of 2000 every
    // imp ticks from tick imp0 (the DUT sees the sample written at tick n at its tick n + 1)
    real f1, f2, a1, a2, t;
    integer n = 0, seed = 1, imp = 0, imp0 = 0;
    initial begin
        if (!$value$plusargs("f1=%f", f1)) f1 = 7.110e6;
        if (!$value$plusargs("f2=%f", f2)) f2 = 7.030e6;
        if (!$value$plusargs("a1=%f", a1)) a1 = 1000.0;
        if (!$value$plusargs("a2=%f", a2)) a2 = 30.0;
    end
    always @(posedge clk) begin
        t = n / 76.8e6;
        if (imp) adc <= (n >= imp0 && (n - imp0) % imp == 0) ? 12'd2000 : 12'd0;
        else adc <= $rtoi(a1 * $sin(2.0 * 3.14159265358979 * f1 * t) + a2 * $sin(2.0 * 3.14159265358979 * f2 * t)
                     + ($random(seed) % 3));
        n = n + 1;
    end

    task cmd(input [5:0] a, input [31:0] d);
        begin
            @(posedge clk); cmd_addr <= a; cmd_data <= d; cmd_rqst <= 1;
            @(posedge clk); cmd_rqst <= 0;
            repeat (20) @(posedge clk);
        end
    endtask
    function [31:0] phase(input real f); phase = $rtoi(f / 76.8e6 * 4294967296.0); endfunction

    integer fo, words = 0;
    always @(posedge rd_clk) begin
        rd_req <= 0;
        if (!rd_empty && !rd_req) begin $fwrite(fo, "%08x\n", rd_data); rd_req <= 1; words = words + 1; end
    end

    integer mode, simus;
    initial begin
        fo = $fopen("words.txt", "w");
        if (!$value$plusargs("mode=%d", mode)) mode = 0;
        if (!$value$plusargs("us=%d", simus)) simus = 2000;
        if (mode >= 2) begin imp = 12061; imp0 = 60000; end
        if (mode == 3) imp = 46061;
        if ($value$plusargs("imp=%d", imp)) ;
        repeat (100) @(posedge clk);
        run = 1;
        repeat (400) @(posedge clk);
        if (mode == 0) begin
            // DDC 0: 7.1 MHz, R2 = 4 (192 kHz), 16-bit
            cmd(6'h20, phase(7.1e6));
            cmd(6'h31, {4'd0, 15'd0, 5'd8, 3'd0, 5'd4});
            cmd(6'h30, {4'd0, 3'd0, 1'b0, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd200});
            // DDC 5: 7.0 MHz, R2 = 1 (768 kHz), 12-bit
            cmd(6'h25, phase(7.0e6));
            cmd(6'h31, {4'd5, 15'd0, 5'd0, 3'd0, 5'd1});
            cmd(6'h30, {4'd5, 3'd0, 1'b0, 1'b0, 1'b1, 3'd0, 4'd0, 6'd0, 9'd50});
            // DDC 14: 7.1 MHz, R2 = 20 (38.4 kHz), 8-bit, R = 1000 (bit 9 in cfg[24])
            cmd(6'h2e, phase(7.1e6));
            cmd(6'h31, {4'd14, 15'd0, 5'd18, 3'd0, 5'd20});
            cmd(6'h30, {4'd14, 3'd0, 1'b1, 1'b0, 1'b1, 3'd2, 4'd0, 6'd0, 9'd488});
        end else if (mode == 2) begin
            // the filter delay: DDCs 0, 1, 2 at DC, R2 = 1, 2, 5, 16-bit (impulses from tick 60000: tools/kodelay.py)
            cmd(6'h31, {4'd0, 15'd0, 5'd0, 3'd0, 5'd1});
            cmd(6'h30, {4'd0, 3'd0, 1'b0, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd50});
            cmd(6'h31, {4'd1, 15'd0, 5'd4, 3'd0, 5'd2});
            cmd(6'h30, {4'd1, 3'd0, 1'b0, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd100});
            cmd(6'h31, {4'd2, 15'd0, 5'd10, 3'd0, 5'd5});
            cmd(6'h30, {4'd2, 3'd0, 1'b0, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd250});
        end else if (mode == 3) begin
            // the same at R2 = 3, 10, 20 (impulses every 46061 ticks: tools/kodelay.py --imp 46061)
            cmd(6'h31, {4'd0, 15'd0, 5'd7, 3'd0, 5'd3});
            cmd(6'h30, {4'd0, 3'd0, 1'b0, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd150});
            cmd(6'h31, {4'd1, 15'd0, 5'd14, 3'd0, 5'd10});
            cmd(6'h30, {4'd1, 3'd0, 1'b0, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd500});
            cmd(6'h31, {4'd2, 15'd0, 5'd18, 3'd0, 5'd20});
            cmd(6'h30, {4'd2, 3'd0, 1'b1, 1'b0, 1'b1, 3'd4, 4'd0, 6'd0, 9'd488});
        end else begin
            // wideband: 11 bits, gain 0
            cmd(6'h32, {25'd0, 3'd0, 1'b0, 2'd0, 1'b1});
        end
        #(simus * 1000.0);
        $display("words %0d", words);
        $fclose(fo);
        $finish;
    end
endmodule
