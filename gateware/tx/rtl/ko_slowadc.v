// ko_slowadc: the stock slow_adc (the MAX11613 on I2C bus 3: reverse power, temperature, PA current, forward power)
// without the general-purpose I2C master: one fixed transaction, done by a small bit sequencer.
//   START, 0x34 write, config byte 0x07 (scan AIN0..AIN3, single-ended), STOP;
//   START, 0x34 read, 8 bytes (ACK each but the last, NACK), STOP; then wait for `sample` and repeat.
// Each channel is 2 bytes, 4 high bits in the first: ainN = {first[3:0], second} (stock).
// Bus timing: quarter bits of 2 clocks (as stock's prescale 2); every release of SCL waits for SCL to read high
// (through the input synchroniser), so the MAX11613's clock stretching (it holds SCL low while it converts) is
// honoured, and the bit rate is about 230 kHz. SDA changes only while SCL is low, a clock after it falls.
// A sweep is published only if the chip acknowledged its address (both times) and the config byte, not all four
// channels read near full scale, and the temperature is one a working board can have (below ~150 °C): a sweep it
// didn't answer reads all ones (SDA floats high), and as 272 °C, full reflected power and 4 A at once it tripped the
// over-temperature and reflected-power protections at key-on. Corrupt sweeps that the chip did acknowledge are seen
// too, mostly ones with a few bits low (forward 3913, reflected 3919, current 4095, temperature 3972 = 266 °C, at a
// key-on): not all near full scale, but the temperature gives them away. The last good values are kept meanwhile;
// `upd` toggles with each sweep published (the reflected-power trip counts sweeps).
// Simulated alongside the stock one against a MAX11613 model (`sim/run_slowadc.sh`, which also takes it away).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_slowadc (
    input  wire        clk,
    input  wire        rst,
    input  wire        sample,
    output reg  [11:0] ain0 = 12'd0,
    output reg  [11:0] ain1 = 12'd0,
    output reg  [11:0] ain2 = 12'd0,
    output reg  [11:0] ain3 = 12'd0,
    output reg         upd = 1'b0,          // toggles when a sweep is published
    input  wire        scl_i,
    output wire        scl_o,
    output wire        scl_t,
    input  wire        sda_i,
    output wire        sda_o,
    output wire        sda_t
);
    // operations, in order
    localparam [3:0] O_START1 = 4'd0, O_ADDRW = 4'd1, O_CFG = 4'd2, O_STOP1 = 4'd3, O_START2 = 4'd4,
                     O_ADDRR = 4'd5, O_RD0 = 4'd6, O_RD7 = 4'd13, O_STOP2 = 4'd14, O_WAIT = 4'd15;

    reg  [3:0] op = O_START1;
    reg  [3:0] bitn = 4'd0;                 // bit of a byte, 0..8 (8: the acknowledge)
    reg  [1:0] qt = 2'd0;                   // quarter of the bit
    reg        dv = 1'b0;                   // 2 clocks a quarter
    reg        scl = 1'b1, sda = 1'b1;      // 1: released
    reg  [7:0] sh = 8'd0;
    reg  [3:0] msn = 4'd0;
    reg [11:0] r0 = 12'd0, r1 = 12'd0, r2 = 12'd0, r3 = 12'd0;    // this sweep, until it's known to be good
    reg        acked = 1'b1;                                        // every address and config byte ACKed
    wire       full = &{r0[11:7], r1[11:7], r2[11:7], r3[11:7]};  // all ≥ 0xF80
    // temperature (ain1) = ((T·0.01) + 0.5) / 3.26 · 4096: 0x9C0 is 149 °C; the PA's own limit (control.v) is 55 °C
    wire       hot = r1 >= 12'h9c0;
    reg  [1:0] si = 2'b11, ci = 2'b11;
    always @(posedge clk) begin si <= {si[0], sda_i}; ci <= {ci[0], scl_i}; end

    assign scl_o = scl; assign scl_t = scl;
    assign sda_o = sda; assign sda_t = sda;

    wire start_op = (op == O_START1) || (op == O_START2);
    wire stop_op  = (op == O_STOP1) || (op == O_STOP2);
    wire rd_op    = (op >= O_RD0) && (op <= O_RD7);
    wire [7:0] wbyte = (op == O_ADDRW) ? 8'h68 : (op == O_CFG) ? 8'h07 : 8'h69;
    // SCL is (to be) high in quarters 2 and 3; it may only advance once SCL reads high
    wire hold = scl && !ci[1];

    always @(posedge clk) begin
        if (rst) begin
            op <= O_START1; bitn <= 4'd0; qt <= 2'd0; dv <= 1'b0; scl <= 1'b1; sda <= 1'b1;
        end else if (op == O_WAIT) begin
            scl <= 1'b1; sda <= 1'b1;
            if (sample) op <= O_START1;
        end else begin
            // the lines for this quarter
            if (start_op) begin
                scl <= 1'b1; sda <= !qt[1];                     // SDA falls with SCL high
            end else if (stop_op) begin
                scl <= qt[1];                                   // SDA low once SCL is low, then rises with SCL high
                if (qt == 2'd3) sda <= 1'b1; else if (!scl) sda <= 1'b0;
            end else begin
                // SDA changes only once SCL is low (the second clock of quarter 0)
                scl <= qt[1];
                if (qt == 2'd0 && !scl) sda <= (bitn == 4'd8) ? (rd_op ? (op == O_RD7) : 1'b1)   // ACK / NACK
                                                              : (rd_op ? 1'b1 : wbyte[3'd7 - bitn[2:0]]);
            end
            if (!hold) begin
                dv <= ~dv;
                if (dv) begin
                    qt <= qt + 2'd1;
                    if (qt == 2'd3) begin
                        if (start_op || stop_op) begin
                            op <= op + 4'd1;
                            if (op == O_START1) acked <= 1'b1;
                            if (op == O_STOP2 && acked && !full && !hot) begin
                                ain0 <= r0; ain1 <= r1; ain2 <= r2; ain3 <= r3; upd <= ~upd;
                            end
                        end else begin
                            if (bitn != 4'd8) sh <= {sh[6:0], si[1]};
                            if (bitn == 4'd8) begin
                                bitn <= 4'd0; op <= op + 4'd1;
                                if (!rd_op && si[1]) acked <= 1'b0;       // SDA high in the acknowledge: NACK
                                if (rd_op) begin
                                    if (!op[0]) msn <= sh[3:0];           // RD0, 2, 4, 6: the high byte
                                    else case (op)
                                        4'd7:  r0 <= {msn, sh};
                                        4'd9:  r1 <= {msn, sh};
                                        4'd11: r2 <= {msn, sh};
                                        4'd13: r3 <= {msn, sh};
                                        default: ;
                                    endcase
                                end
                            end else bitn <= bitn + 4'd1;
                        end
                    end
                end
            end
        end
    end
endmodule

`default_nettype wire
