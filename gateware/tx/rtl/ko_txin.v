// ko_txin: HLT1 datagrams (TX samples, host -> radio port 1024; gateware/tx/protocol.md) in the Ethernet receive
// clock domain: parses the header, places each sample in the TX ring at its position, and tells ko_tx (ADC clock)
// about bursts through mailboxes (fields held, then a toggle; the toggles are at least a datagram apart).
//
// Positions: the ring holds one continuous sample stream; position P (16 bits, ring address P mod 2048). Burst b
// starts at Pb = hw (the high-water mark: one past the highest position written), its sample k is at Pb + k.
//   - new burst: index 0 and a new burst number. A burst still open (no last datagram) is ended at hw (abort).
//   - index ahead of the next expected: the gap stays zero (ring positions never written read as zero); fault gap.
//   - index behind, or another burst's datagram: dropped, counted late.
//   - no room (the reader, synchronised, less than 2048 - 8 behind the datagram's end): dropped, fault overflow.
//   - abort flag or key clear: the burst ends at hw, abort.
// Ending posts END {burst, Pe, abort}; starting posts START {burst, Pb, scheduled, start tick, format}.
// Status for HLS1 (seq of the last HLT1, current burst, zero-filled samples, late datagrams) is held in a copy that
// stops changing while ko_us reads it (lock / ack).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.

`default_nettype none

module ko_txin (
    input  wire        clk,
    input  wire [15:0] eth_port,
    input  wire        eth_broadcast,
    input  wire        eth_valid,
    input  wire  [7:0] eth_data,
    // from ko_tx (ADC clock): TX allowed (level), the reader's position (value + toggle)
    input  wire        allowed_in,
    input  wire [15:0] rpos_in,
    input  wire        rp_tgl_in,
    // ring port A
    output reg         we = 1'b0,
    output reg  [10:0] wa = 11'd0,
    output reg  [31:0] wd = 32'd0,
    // mailboxes to ko_tx
    output reg         st_tgl = 1'b0,
    output wire [15:0] st_burst,            // (the parser's own registers: held until the next HLT1's header)
    output wire [15:0] st_pb,
    output reg         st_sched = 1'b0,
    output wire [47:0] st_tick,
    output reg         st_fmt = 1'b0,
    output reg         en_tgl = 1'b0,
    output wire [15:0] en_burst,           // (low 4 bits: ko_tx compares those)
    output reg  [15:0] en_pe = 16'd0,
    output reg         en_abort = 1'b0,
    output reg         hw_tgl = 1'b0,
    output reg  [15:0] hw = 16'd0,
    output reg         pkt_tgl = 1'b0,      // an HLT1 arrived (watchdog, HLS1)
    output reg         gap_tgl = 1'b0,
    output reg         ovf_tgl = 1'b0,
    output reg         late_tgl = 1'b0,
    // HLS1 fields
    input  wire        lock,
    output reg         ack = 1'b0,
    output reg  [31:0] h_seq = 32'd0,
    output reg  [15:0] h_burst = 16'd0,
    output reg  [15:0] h_zf = 16'd0,
    output reg  [15:0] h_late = 16'd0
);
    // ---- clock-domain crossings
    reg [2:0]  al_s = 3'd0, rp_s = 3'd0, lk_s = 3'd0;
    reg [15:0] rpos = 16'd0;
    always @(posedge clk) begin
        al_s <= {al_s[1:0], allowed_in};
        rp_s <= {rp_s[1:0], rp_tgl_in};
        lk_s <= {lk_s[1:0], lock};
        if (rp_s[2] ^ rp_s[1]) rpos <= rpos_in;
    end
    wire allowed = al_s[2];

    // ---- state
    reg [15:0] cur = 16'd0;                 // current burst number
    reg        bopen = 1'b0;                // a burst open (started, not ended)
    reg [23:0] expi = 24'd0;                // next expected sample index of the burst
    reg [15:0] pb = 16'd0;                  // its base position
    reg [31:0] seq = 32'd0;
    reg [15:0] zf = 16'd0, late = 16'd0;

    // ---- parser
    reg        v_d = 1'b0;
    reg [10:0] bc = 11'd0;                  // byte number in the datagram
    reg        ok = 1'b0;                   // port 1024, not broadcast, 'HLT1' so far
    reg [31:0] f_idx = 32'd0;
    reg [47:0] f_tick = 48'd0;
    reg [7:0]  f_flags = 8'd0, f_fmt = 8'd0;
    reg [15:0] f_n = 16'd0, f_burst = 16'd0;
    reg        acc = 1'b0;                  // writing this datagram's samples
    reg        lastf = 1'b0;                // its last flag
    reg [15:0] p = 16'd0;                   // position of the next sample
    reg [8:0]  left = 9'd0;                 // samples still to take
    reg [1:0]  sb = 2'd0;                   // byte within the sample
    reg [23:0] sw = 24'd0;
    reg        hw_upd = 1'b0;

    assign st_burst = cur;
    reg [3:0] en_b = 4'd0;
    assign en_burst = {12'd0, en_b};
    assign st_pb = pb;
    assign st_tick = f_tick;

    // header pre-computation (registered as the bytes arrive; the decision is the clock after byte 23)
    reg         dec = 1'b0, endp = 1'b0;
    reg  [8:0]  nsamp = 9'd0;               // samples in the datagram, at most 360
    reg  [15:0] p0 = 16'd0, hr = 16'd0, pr = 16'd0, lim = 16'd2040;
    reg         idx0 = 1'b0, ige = 1'b0, igt = 1'b0;
    reg  [15:0] dgap = 16'd0;
    reg         hwadv = 1'b0;
    reg         started = 1'b0;             // a burst has been seen since power-up (any number is new then)
    wire        newb  = idx0 && (f_burst != cur || !started);
    wire        mine  = bopen && f_burst == cur;
    always @(posedge clk) begin
        nsamp <= (f_n > 16'd360) ? 9'd360 : f_n[8:0];
        p0    <= pb + f_idx[15:0];
        hr    <= hw - rpos;                 // the ring's level (0..2040)
        pr    <= p0 - rpos;                 // the datagram's start, ahead of the reader
        lim   <= 16'd2040 - {7'd0, nsamp};  // room: start + nsamp - rpos <= 2040
        idx0  <= (f_idx == 32'd0);
        ige   <= (f_idx[23:0] >= expi);
        igt   <= (f_idx[23:0] > expi);
        dgap  <= f_idx[15:0] - expi[15:0];
        hwadv <= (p - hw) < 16'h8000 && p != hw;   // (p's last write is at least a clock before endp)
    end

    always @(posedge clk) begin
        we <= 1'b0;
        hw_upd <= 1'b0;
        v_d <= eth_valid;
        dec <= 1'b0;
        endp <= v_d && !eth_valid;
        if (eth_valid) begin
            bc <= v_d ? bc + 11'd1 : 11'd1;
            if (!v_d) ok <= (eth_port == 16'd1024) && !eth_broadcast && eth_data == 8'h48;   // 'H'
            else if (bc < 11'd24) begin
                case (bc)
                    11'd1: ok <= ok && eth_data == 8'h4c;   // 'L'
                    11'd2: ok <= ok && eth_data == 8'h54;   // 'T'
                    11'd3: ok <= ok && eth_data == 8'h31;   // '1'
                    // the seq of the last HLT1 (the magic is checked by byte 3)
                    11'd4: if (ok) seq[7:0] <= eth_data;   11'd5: if (ok) seq[15:8] <= eth_data;
                    11'd6: if (ok) seq[23:16] <= eth_data; 11'd7: if (ok) seq[31:24] <= eth_data;
                    11'd8: f_idx[7:0] <= eth_data;   11'd9: f_idx[15:8] <= eth_data;
                    11'd10: f_idx[23:16] <= eth_data; 11'd11: f_idx[31:24] <= eth_data;
                    11'd12: f_tick[7:0] <= eth_data;  11'd13: f_tick[15:8] <= eth_data;
                    11'd14: f_tick[23:16] <= eth_data; 11'd15: f_tick[31:24] <= eth_data;
                    11'd16: f_tick[39:32] <= eth_data; 11'd17: f_tick[47:40] <= eth_data;
                    11'd18: f_flags <= eth_data;      11'd19: f_fmt <= eth_data;
                    11'd20: f_n[7:0] <= eth_data;     11'd21: f_n[15:8] <= eth_data;
                    11'd22: f_burst[7:0] <= eth_data;
                    11'd23: begin f_burst[15:8] <= eth_data; dec <= ok; acc <= 1'b0; lastf <= 1'b0; sb <= 2'd0; end
                    default: ;
                endcase
            end else begin
                // ---- samples: s16 I, s16 Q, little-endian (bytes shift whether or not they are taken)
                sb <= sb + 2'd1;
                if (sb != 2'd3) sw <= {eth_data, sw[23:8]};
                else if (acc && left != 9'd0) begin
                    we <= 1'b1; wa <= p[10:0]; wd <= {sw[15:0], eth_data, sw[23:16]};
                    p <= p + 16'd1; left <= left - 9'd1;
                end
            end
        end
        if (dec) begin
            // ---- the header is complete: decide
            pkt_tgl <= ~pkt_tgl;
            if (!allowed) begin
                if (bopen) begin bopen <= 1'b0; en_b <= cur[3:0]; en_pe <= hw; en_abort <= 1'b1; en_tgl <= ~en_tgl; end
            end else if (f_flags[4] || !f_flags[0]) begin                     // abort / key clear
                if (mine) begin bopen <= 1'b0; en_b <= cur[3:0]; en_pe <= hw; en_abort <= 1'b1; en_tgl <= ~en_tgl; end
            end else if (newb) begin
                if (bopen) begin en_b <= cur[3:0]; en_pe <= hw; en_abort <= 1'b1; en_tgl <= ~en_tgl; end
                cur <= f_burst; bopen <= 1'b1; started <= 1'b1; pb <= hw; expi <= {15'd0, nsamp};
                st_sched <= f_flags[2]; st_fmt <= f_fmt[0]; st_tgl <= ~st_tgl;
                if (hr > lim) ovf_tgl <= ~ovf_tgl;
                else begin acc <= 1'b1; lastf <= f_flags[1]; p <= hw; left <= nsamp; end
            end else if (mine && ige) begin
                if (igt) begin gap_tgl <= ~gap_tgl; zf <= zf + dgap; end
                if (pr > lim) ovf_tgl <= ~ovf_tgl;
                else begin
                    acc <= 1'b1; lastf <= f_flags[1]; p <= p0; left <= nsamp;
                    expi <= f_idx[23:0] + {15'd0, nsamp};
                end
            end else begin
                late <= late + 16'd1; late_tgl <= ~late_tgl;
            end
        end
        if (endp) begin
            // ---- end of the datagram (a clock after the decision at the earliest)
            if (acc) begin
                acc <= 1'b0;
                if (hwadv) begin hw <= p; hw_upd <= 1'b1; end
                if (lastf) begin bopen <= 1'b0; en_b <= cur[3:0]; en_pe <= p; en_abort <= 1'b0; en_tgl <= ~en_tgl; end
            end
        end
        if (hw_upd) hw_tgl <= ~hw_tgl;
        // HLS1 copy
        ack <= lk_s[2];
        if (!lk_s[2]) begin h_seq <= seq; h_burst <= cur; h_zf <= zf; h_late <= late; end
    end
endmodule

`default_nettype wire


// ko_dsgate: the stock protocol-1 parser (dsopenhpsdr1) sees a datagram only if it starts with EF. Its state machine
// goes back to its start after any byte that doesn't continue a match, so it finds EF FE xx at any offset of a
// datagram it doesn't consume: in an HLT1 datagram's samples, EF FE 04 xx was a run/stop (bit 7 clear re-armed the
// host watchdog, which then stopped the stream) and EF FE 03 02 would start a flash erase. Its valid is dropped
// from a datagram's second byte on when the first wasn't EF (a dropped valid also returns it to its start).
module ko_dsgate (
    input  wire       clk,
    input  wire       eth_valid,
    input  wire [7:0] eth_data,
    output wire       ds_valid
);
    reg v_d = 1'b0, other = 1'b0;
    always @(posedge clk) begin
        v_d <= eth_valid;
        if (eth_valid && !v_d) other <= eth_data != 8'hef;
    end
    assign ds_valid = eth_valid && !(v_d && other);
endmodule
