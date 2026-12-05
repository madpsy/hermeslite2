// Behavioural models of the Intel primitives used by the gateware, for iverilog simulation only.
`timescale 1ns/1ps
module lpm_mult #(
    parameter lpm_hint = "", parameter lpm_pipeline = 2, parameter lpm_representation = "SIGNED",
    parameter lpm_type = "LPM_MULT", parameter lpm_widtha = 18, parameter lpm_widthb = 18, parameter lpm_widthp = 36
) (
    input clock, input [lpm_widtha-1:0] dataa, input [lpm_widthb-1:0] datab, output [lpm_widthp-1:0] result,
    input aclr, input clken, input sclr, input sum
);
    reg [lpm_widthp-1:0] p [0:7];
    integer k;
    wire signed [lpm_widthp-1:0] sprod = $signed(dataa) * $signed(datab);
    wire        [lpm_widthp-1:0] uprod = dataa * datab;
    wire        [lpm_widthp-1:0] prod  = (lpm_representation == "UNSIGNED") ? uprod : sprod;
    always @(posedge clock) begin
        p[0] <= prod;
        for (k = 1; k < 8; k = k + 1) p[k] <= p[k-1];
    end
    assign result = p[lpm_pipeline-1];
endmodule

module dcfifo #(
    parameter intended_device_family = "", parameter lpm_numwords = 2048, parameter lpm_showahead = "ON",
    parameter lpm_type = "dcfifo", parameter lpm_width = 32, parameter lpm_widthu = 11,
    parameter overflow_checking = "ON", parameter underflow_checking = "ON", parameter rdsync_delaypipe = 4,
    parameter wrsync_delaypipe = 4, parameter use_eab = "ON"
) (
    input aclr, input wrclk, input wrreq, input [lpm_width-1:0] data, output [lpm_widthu-1:0] wrusedw,
    output wrfull, input rdclk, input rdreq, output [lpm_width-1:0] q, output [lpm_widthu-1:0] rdusedw,
    output rdempty
);
    reg [lpm_width-1:0] mem [0:lpm_numwords-1];
    integer wp = 0, rp = 0;
    wire [31:0] used = wp - rp;
    always @(posedge wrclk or posedge aclr)
        if (aclr) wp <= 0;
        else if (wrreq && used < lpm_numwords) begin mem[wp % lpm_numwords] <= data; wp <= wp + 1; end
    always @(posedge rdclk or posedge aclr)
        if (aclr) rp <= 0;
        else if (rdreq && wp != rp) rp <= rp + 1;
    assign q = mem[rp % lpm_numwords];
    assign wrusedw = used[lpm_widthu-1:0];
    assign wrfull = used >= lpm_numwords;
    assign rdusedw = used[lpm_widthu-1:0];
    assign rdempty = (wp == rp);
endmodule
