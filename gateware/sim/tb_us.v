// Testbench: ko_us's DDC datagrams (header bytes, ADC status, word order). sim/run_us.sh
`timescale 1ns/1ps
module tb_us;
    reg clk = 0;
    always #4 clk = ~clk;
    reg [31:0] word = 32'h1000, adc_stat = 32'h0003_0123, adc_win = 32'd77;
    reg adc_tgl = 0, en = 0;
    wire rd_req; wire [7:0] tx; wire [1:0] treq; wire [10:0] tlen;
    always @(posedge clk) if (rd_req) word <= word + 1;
    ko_us dut (.clk(clk), .have_ip(1'b1), .run(1'b1), .wb_mode(1'b0), .idhermeslite(1'b1), .mac(48'h001cc0a23f15),
        .discover_port(1'b0), .discover_rqst(1'b0), .udp_tx_enable(en), .udp_tx_request(treq), .udp_tx_data(tx),
        .udp_tx_length(tlen), .rd_data(word), .rd_used(11'd1000), .rd_empty(1'b0), .rd_req(rd_req),
        .static_ip(32'd0), .alt_mac(16'd0), .eeprom_config(8'd0), .watchdog_up(), .usethasmi_send_more(1'b0),
        .usethasmi_erase_done(1'b0), .usethasmi_ack(), .alt_resp_rqst(1'b0), .resp_data(32'd0), .resp_control(8'd0),
        .temperature(12'd0), .fwdpwr(12'd0), .revpwr(12'd0), .bias(12'd0), .adc_stat(adc_stat), .adc_win(adc_win),
        .adc_tgl(adc_tgl));
    always @(posedge clk) en <= treq != 0;
    // the status changes every 3000 clocks, at times that fall inside datagrams too
    always begin repeat (3000) @(posedge clk); adc_win <= adc_win + 1; adc_stat <= adc_stat + 32'h0001_0001;
                 repeat (2) @(posedge clk); adc_tgl <= ~adc_tgl; end
    integer fo, n = 0;
    initial fo = $fopen("us_bytes.txt", "w");
    reg ins = 0;
    always @(posedge clk) begin
        if (dut.state == dut.DSEND) begin $fwrite(fo, "%02x\n", tx); ins <= 1; end
        else if (ins) begin $fwrite(fo, "--\n"); ins <= 0; n = n + 1; end
        if (n == 12) begin $fclose(fo); $finish; end
    end
endmodule
