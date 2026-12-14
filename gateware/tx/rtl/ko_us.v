// ko_us: upstream (radio -> PC) UDP sender.
//
// Discovery replies, flash (ASMI) replies and port-1025 response replies are those of the HL2's usopenhpsdr1.v,
// unchanged, so discovery, hl2tool's flashing and the EEPROM settings keep working. The HPSDR IQ (EP6) packets are
// replaced by kiwi-offload datagrams, sent from port 1024 to the address that started the radio (EF FE 04 01):
//
//   'KOD1' datagram header (12 bytes, little-endian): magic, u32 seq, u16 first frame offset (0), u16 payload length
//   DDC mode:  'KOW2' frame (24 bytes): magic, u32 frame seq, u32 ADC status window (where kiwi-offload has u16 nch,
//              u16 decim), u32 ADC status (kiwi-offload: u16 flags, u16 out_gain; the relay rewrites both), u32
//              rd_index (word index since the stream started), u32 nwords; then nwords
//              32-bit words (little-endian), whole 16-word groups: up to 22 groups, or fewer after ~260 us.
//   Wideband:  'HLW1' frame (24 bytes): magic, u32 ADC status, u48 ADC tick of the first sample (76.8 MHz clock),
//              u8 bits, u8 flags (bit 0: earlier blocks dropped; bit 1: real samples), u32 block seq, u32 nwords; then
//              the block's words: the 76.8 MS/s real ADC samples, B bits each, MSB first within each 32-bit word.
//   ADC status: {u16 clipped samples counted (wrapping; at most 255 per 0.85 ms window), 5 zero bits, u11 the peak
//              magnitude of the last 0.85 ms window (2047 = full scale)}; its window ended at ADC tick window * 2^16
//              (the first datagram with a new window leaves within a few microseconds while data flows)
//
// Copyright (c) 2026 madpsy. GPL v3 or later. The discovery / ASMI / response states are from usopenhpsdr1.v,
// Hermes-Lite 2 (GPL v2 or later; (C) Steve Haynal KF7O and the openHPSDR authors).

module ko_us (
  input                clk                 ,
  input                have_ip             ,
  input                run                 ,
  input                wb_mode             ,
  input                idhermeslite        ,
  input        [47:0]  mac                 ,
  input                discover_port       ,
  input                discover_rqst       ,
  input                udp_tx_enable       ,
  output logic [ 1:0]  udp_tx_request      ,
  output logic [ 7:0]  udp_tx_data         ,
  output logic [10:0]  udp_tx_length = 'd0 ,
  // stream FIFO (show-ahead)
  input        [31:0]  rd_data             ,
  input        [10:0]  rd_used             ,
  input                rd_empty            ,
  output logic         rd_req              ,
  input        [31:0]  static_ip           ,
  input        [15:0]  alt_mac             ,
  input        [ 7:0]  eeprom_config       ,
  output logic         watchdog_up = 1'b0  ,
  input                usethasmi_send_more ,
  input                usethasmi_erase_done,
  output logic         usethasmi_ack       ,
  input                alt_resp_rqst       ,
  input        [31:0]  resp_data           ,
  input        [ 7:0]  resp_control        ,
  input        [11:0]  temperature         ,
  input        [11:0]  fwdpwr              ,
  input        [11:0]  revpwr              ,
  input        [11:0]  bias                ,
  // ADC status from the radio's clock domain: stable for 0.85 ms after each adc_tgl edge
  input        [31:0]  adc_stat            ,
  input        [31:0]  adc_win             ,
  input                adc_tgl             ,
  // TX status (HLS1): requests from the TX's two domains, their fields held while hls_lock is acknowledged
  input                hls_tgl_a           ,
  input                hls_tgl_b           ,
  output logic         hls_lock = 1'b0     ,
  input                hls_ack_a           ,
  input                hls_ack_b           ,
  input        [31:0]  h_seq               ,
  input        [15:0]  h_burst             ,
  input        [15:0]  h_level             ,
  input        [ 7:0]  h_state             ,
  input        [ 7:0]  h_atu               ,
  input        [15:0]  h_faults            ,
  input        [47:0]  h_now               ,
  input        [47:0]  h_kon               ,
  input        [47:0]  h_koff              ,
  input        [ 7:0]  h_in                ,
  input        [15:0]  h_zf                ,
  input        [15:0]  h_late              ,
  input        [23:0]  diag_g,               // ko_diag's counts, Gray-coded (another clock)
  input        [23:0]  fq_g                  // ko_diag's clock measurement, Gray-coded (another clock)
);

parameter           NR = 8'd15;
parameter           VERSION_MAJOR = 8'h0;
parameter           VERSION_MINOR = 8'h0;
parameter           BOARD = 5;
parameter           BANDSCOPE_BITS = 2'b01;
parameter           CAPS = 8'h00;           // discovery byte 0x16: capabilities (bit 0: TX; bit 1: 0x36's long key-down; gateware/tx/protocol.md)

localparam START     = 4'd0,
           DISCOVER1 = 4'd1,
           DISCOVER2 = 4'd2,
           DESC0     = 4'd3,
           DESC1     = 4'd4,
           WAITW     = 4'd5,
           DREQ      = 4'd6,
           DSEND     = 4'd7,
           HLOCK     = 4'd8,
           HREQ      = 4'd9,
           HSEND     = 4'd10,
           HUNLOCK   = 4'd11;

logic [ 3:0] state = START, state_next;
logic [ 5:0] dbyte_no = 6'h0, dbyte_no_next;
logic [10:0] udp_tx_length_next;
logic [ 7:0] discover_data = 'd0, discover_data_next;
logic [ 1:0] discover_state = 2'b00;
logic        discover_rst;

// ---- data path registers
logic [10:0] bc = 0, bc_next;               // byte counter within the datagram
logic [10:0] bn = 1, bn_next;               // bc + 1 (registered: keeps the adder out of the header-byte mux)
logic        bh = 1'b1, bh_next;            // bn < 36: a header byte next
logic [10:0] plen = 0, plen_next;           // payload length after the KOD1 header
logic [ 9:0] nw = 0, nw_next;               // words in this datagram
logic [ 7:0] obyte = 0, obyte_next;
logic [31:0] dseq = 0, fseq = 0, wseq = 0, rd_index = 0;
logic        dsent;                         // a data datagram has gone out
logic [31:0] d0 = 0, d1 = 0;
logic        d0_ld, d1_ld;
logic [15:0] wait_cnt = 0;
logic        wb_q = 1'b0;

always @(posedge clk) begin
  if (discover_rqst & ~discover_state[1]) discover_state <= {1'b1,discover_port};
  else if (alt_resp_rqst & ~discover_state[1]) discover_state <= 2'b11;
  else if (discover_rst) discover_state <= 2'b00;
end

// watchdog: dsopenhpsdr1 stops the radio after 4095 of these toggles without an EP2 (host keepalive) packet
logic [16:0] wd_cnt = 0;
always @(posedge clk) begin
  wd_cnt <= wd_cnt + 17'd1;
  if (&wd_cnt) watchdog_up <= ~watchdog_up;
end

// wideband block: words / samples from its bits field
logic [ 7:0] wb_bits;
logic [ 9:0] wb_words, wb_samples;
logic        wb_valid;
assign wb_bits = d1[23:16];
always_comb begin
  wb_valid = 1'b1;
  case (wb_bits)
    8'd8:    begin wb_words = 10'd256; wb_samples = 10'd512; end
    8'd10:   begin wb_words = 10'd320; wb_samples = 10'd512; end
    8'd11:   begin wb_words = 10'd352; wb_samples = 10'd512; end
    8'd12:   begin wb_words = 10'd336; wb_samples = 10'd448; end
    default: begin wb_words = 10'd0;   wb_samples = 10'd0; wb_valid = 1'b0; end
  endcase
end

// header byte k (0..35) of the datagram being sent
function [7:0] hdr(input [5:0] k, input wb, input [31:0] dseq, input [31:0] fseq, input [10:0] plen,
                   input [31:0] idx, input [9:0] nw, input [31:0] d0, input [31:0] d1, input [31:0] st,
                   input [31:0] wn);
  case (k)
    6'd0:  hdr = 8'h4b;  6'd1: hdr = 8'h4f;  6'd2: hdr = 8'h44;  6'd3: hdr = 8'h31;    // 'KOD1'
    6'd4:  hdr = dseq[7:0];   6'd5: hdr = dseq[15:8];  6'd6: hdr = dseq[23:16]; 6'd7: hdr = dseq[31:24];
    6'd8:  hdr = 8'h00;  6'd9: hdr = 8'h00;
    6'd10: hdr = plen[7:0];   6'd11: hdr = {5'd0, plen[10:8]};
    6'd12: hdr = wb ? 8'h48 : 8'h4b;  6'd13: hdr = wb ? 8'h4c : 8'h4f;                 // 'HLW1' / 'KOW2'
    6'd14: hdr = 8'h57;               6'd15: hdr = wb ? 8'h31 : 8'h32;
    6'd16: hdr = wb ? st[7:0]   : fseq[7:0];
    6'd17: hdr = wb ? st[15:8]  : fseq[15:8];
    6'd18: hdr = wb ? st[23:16] : fseq[23:16];
    6'd19: hdr = wb ? st[31:24] : fseq[31:24];
    6'd20: hdr = wb ? d0[7:0]   : wn[7:0];
    6'd21: hdr = wb ? d0[15:8]  : wn[15:8];
    6'd22: hdr = wb ? d0[23:16] : wn[23:16];
    6'd23: hdr = wb ? d0[31:24] : wn[31:24];
    6'd24: hdr = wb ? d1[7:0]   : st[7:0];
    6'd25: hdr = wb ? d1[15:8]  : st[15:8];
    6'd26: hdr = wb ? d1[23:16] : st[23:16];
    6'd27: hdr = wb ? d1[31:24] : st[31:24];
    6'd28: hdr = idx[7:0];  6'd29: hdr = idx[15:8];  6'd30: hdr = idx[23:16];  6'd31: hdr = idx[31:24];
    6'd32: hdr = nw[7:0];   6'd33: hdr = {6'd0, nw[9:8]};
    default: hdr = 8'd0;
  endcase
endfunction

// HLS1: a request from either TX domain (toggles); the fields are read only while both domains acknowledge the lock
logic [2:0]  hq_a = 3'd0, hq_b = 3'd0;
logic [1:0]  ha_a = 2'd0, ha_b = 2'd0;
logic        h_pend = 1'b0, h_clr;
logic        h_lock_next;
always @(posedge clk) begin
  hq_a <= {hq_a[1:0], hls_tgl_a};
  hq_b <= {hq_b[1:0], hls_tgl_b};
  ha_a <= {ha_a[0], hls_ack_a};
  ha_b <= {ha_b[0], hls_ack_b};
  if ((hq_a[2] ^ hq_a[1]) | (hq_b[2] ^ hq_b[1])) h_pend <= 1'b1;
  else if (h_clr) h_pend <= 1'b0;
  hls_lock <= h_lock_next;
end
function [7:0] hlsb(input [5:0] k, input [31:0] seq, input [15:0] burst, input [15:0] lvl, input [7:0] st,
                    input [7:0] atu, input [15:0] flt, input [47:0] now, input [47:0] kon, input [47:0] koff,
                    input [11:0] fwd, input [11:0] rev, input [11:0] tmp, input [11:0] cur, input [15:0] zf,
                    input [15:0] late, input [7:0] inp);
  case (k)
    6'd0: hlsb = 8'h48;  6'd1: hlsb = 8'h4c;  6'd2: hlsb = 8'h53;  6'd3: hlsb = 8'h31;     // 'HLS1'
    6'd4: hlsb = seq[7:0];   6'd5: hlsb = seq[15:8];  6'd6: hlsb = seq[23:16];  6'd7: hlsb = seq[31:24];
    6'd8: hlsb = burst[7:0]; 6'd9: hlsb = burst[15:8];
    6'd10: hlsb = lvl[7:0];  6'd11: hlsb = lvl[15:8];
    6'd12: hlsb = st;        6'd13: hlsb = atu;
    6'd14: hlsb = flt[7:0];  6'd15: hlsb = flt[15:8];
    6'd16: hlsb = now[7:0];  6'd17: hlsb = now[15:8];  6'd18: hlsb = now[23:16];
    6'd19: hlsb = now[31:24]; 6'd20: hlsb = now[39:32]; 6'd21: hlsb = now[47:40];
    6'd22: hlsb = kon[7:0];  6'd23: hlsb = kon[15:8];  6'd24: hlsb = kon[23:16];
    6'd25: hlsb = kon[31:24]; 6'd26: hlsb = kon[39:32]; 6'd27: hlsb = kon[47:40];
    6'd28: hlsb = koff[7:0]; 6'd29: hlsb = koff[15:8]; 6'd30: hlsb = koff[23:16];
    6'd31: hlsb = koff[31:24]; 6'd32: hlsb = koff[39:32]; 6'd33: hlsb = koff[47:40];
    6'd34: hlsb = fwd[7:0];  6'd35: hlsb = {4'd0, fwd[11:8]};
    6'd36: hlsb = rev[7:0];  6'd37: hlsb = {4'd0, rev[11:8]};
    6'd38: hlsb = tmp[7:0];  6'd39: hlsb = {4'd0, tmp[11:8]};
    6'd40: hlsb = cur[7:0];  6'd41: hlsb = {4'd0, cur[11:8]};
    6'd42: hlsb = zf[7:0];   6'd43: hlsb = zf[15:8];
    6'd44: hlsb = late[7:0]; 6'd45: hlsb = late[15:8];
    6'd46: hlsb = inp;
    default: hlsb = 8'h00;
  endcase
endfunction

// the next HLS1 byte, a clock ahead (hsel: the index of the byte HSEND sends next clock)
logic [5:0] hsel = 6'd1;
logic [7:0] hbyte = 8'h00;
always @(posedge clk) begin
  hsel  <= (state == HREQ) ? (udp_tx_enable ? 6'd2 : 6'd1) : (state == HSEND) ? hsel + 6'd1 : 6'd1;
  hbyte <= hlsb(hsel, h_seq, h_burst, h_level, h_state, h_atu, h_faults, h_now, h_kon, h_koff,
                fwdpwr, revpwr, temperature, bias, h_zf, h_late, h_in);
end

// the ADC status: latched a few clocks after its toggle (it holds for 0.85 ms after one)
logic [2:0]  st_sync = 3'd0;
logic [31:0] stat_r = 32'd0, win_r = 32'd0, stat_h = 32'd0, win_h = 32'd0;
always @(posedge clk) begin
  st_sync <= {st_sync[1:0], adc_tgl};
  if (st_sync[2] ^ st_sync[1]) begin stat_r <= adc_stat; win_r <= adc_win; end
  if (state == DREQ) begin stat_h <= stat_r; win_h <= win_r; end     // (one datagram's header: one status)
end

// ko_diag's counts: two flops a bit (Gray: a count that was), then binary, for discovery bytes 0x24..0x27
logic [23:0] dg1 = 24'd0, dg2 = 24'd0;
always @(posedge clk) begin dg1 <= diag_g; dg2 <= dg1; end
// and its clock measurement, sent in Gray (the host decodes it: no logic here, where timing is tight): a value that
// was, or (it changes every 8 ms, by a count or two) one next to it
logic [23:0] fg1 = 24'd0, fg2 = 24'd0;
always @(posedge clk) begin fg1 <= fq_g; fg2 <= fg1; end
function [3:0] g2b(input [3:0] g);
  g2b = {g[3], g[3] ^ g[2], g[3] ^ g[2] ^ g[1], g[3] ^ g[2] ^ g[1] ^ g[0]};
endfunction
wire [23:0] diag = {g2b(dg2[23:20]), g2b(dg2[19:16]), g2b(dg2[15:12]), g2b(dg2[11:8]), g2b(dg2[7:4]), g2b(dg2[3:0])};

always @(posedge clk) begin
  state <= state_next;
  dbyte_no <= dbyte_no_next;
  discover_data <= discover_data_next;
  udp_tx_length <= udp_tx_length_next;
  bc <= bc_next; bn <= bn_next; bh <= bh_next; plen <= plen_next; nw <= nw_next; obyte <= obyte_next;
  if (d0_ld) d0 <= rd_data;
  if (d1_ld) d1 <= rd_data;
  wb_q <= wb_mode;
  if (~run | (wb_q != wb_mode)) begin
    rd_index <= 0; fseq <= 0; wseq <= 0;
    if (~run) dseq <= 0;
  end else if (dsent) begin
    dseq <= dseq + 1;
    if (wb_mode) wseq <= wseq + 1;
    else begin fseq <= fseq + 1; rd_index <= rd_index + {22'd0, nw}; end
  end
  // partial datagrams (DDC mode): send what there is once a group has waited ~2^15 clocks
  if (state != START || rd_used[10:4] == 0 || wb_mode) wait_cnt <= 0;
  else if (~wait_cnt[15]) wait_cnt <= wait_cnt + 1;
end

always_comb begin
  state_next = state;
  dbyte_no_next = dbyte_no;
  discover_data_next = discover_data;
  udp_tx_length_next = udp_tx_length;
  bc_next = bc; bn_next = bn; bh_next = bh; plen_next = plen; nw_next = nw; obyte_next = obyte;
  udp_tx_data = discover_data;
  udp_tx_request = 2'b00;
  usethasmi_ack = 1'b0;
  discover_rst = 1'b0;
  rd_req = 1'b0;
  d0_ld = 1'b0; d1_ld = 1'b0;
  dsent = 1'b0;
  h_clr = 1'b0;
  h_lock_next = hls_lock;

  case (state)
    START: begin
      if (discover_state[1] | usethasmi_erase_done | usethasmi_send_more) begin
        udp_tx_length_next = 'h3c;
        state_next = DISCOVER1;
      end else if (h_pend & run & have_ip & ~ha_a[1] & ~ha_b[1]) begin
        h_clr = 1'b1; h_lock_next = 1'b1;
        state_next = HLOCK;
      end else if (run & have_ip & ~wb_mode & ((rd_used[10:4] >= 7'd22) | ((rd_used[10:4] != 0) & wait_cnt[15]))) begin
        nw_next = (rd_used[10:4] >= 7'd22) ? 10'd352 : {rd_used[9:4], 4'd0};
        state_next = DREQ;
      end else if (run & have_ip & wb_mode & (rd_used >= 11'd2)) begin
        state_next = DESC0;
      end
    end

    DISCOVER1: begin
      dbyte_no_next = 'h3a;
      udp_tx_data = discover_data;
      udp_tx_request = (usethasmi_erase_done | usethasmi_send_more) ? 2'b10 : discover_state;
      discover_data_next = 8'hef;
      if (udp_tx_enable) begin
        discover_rst = 1'b1;
        state_next = DISCOVER2;
      end
    end

    DISCOVER2: begin
      dbyte_no_next = dbyte_no - 6'd1;
      udp_tx_data = discover_data;
      case (dbyte_no)
        6'h3a: discover_data_next = 8'hfe;
        6'h39: discover_data_next = usethasmi_erase_done ? 8'h03 : (usethasmi_send_more ? 8'h04 : (run ? 8'h03 : 8'h02));
        6'h38: discover_data_next = mac[47:40];
        6'h37: discover_data_next = mac[39:32];
        6'h36: discover_data_next = mac[31:24];
        6'h35: discover_data_next = mac[23:16];
        6'h34: discover_data_next = mac[15:8];
        6'h33: discover_data_next = mac[7:0];
        6'h32: discover_data_next = VERSION_MAJOR;
        6'h31: discover_data_next = idhermeslite ? 8'h06 : 8'h01;
        6'h30: discover_data_next = {eeprom_config[7:5],5'b0000};
        6'h2f: discover_data_next = 8'h00;
        6'h2e: discover_data_next = static_ip[31:24];
        6'h2d: discover_data_next = static_ip[23:16];
        6'h2c: discover_data_next = static_ip[15:8];
        6'h2b: discover_data_next = static_ip[7:0];
        6'h2a: discover_data_next = alt_mac[15:8];
        6'h29: discover_data_next = alt_mac[7:0];
        6'h28: discover_data_next = NR;
        6'h27: discover_data_next = {BANDSCOPE_BITS, BOARD[5:0]};
        6'h26: discover_data_next = VERSION_MINOR;
        6'h25: discover_data_next = CAPS;
        6'h24: discover_data_next = resp_data[31:24];
        6'h23: discover_data_next = resp_data[23:16];
        6'h22: discover_data_next = resp_data[15:8];
        6'h21: discover_data_next = resp_data[7:0];
        6'h20: discover_data_next = resp_control;
        6'h1f: discover_data_next = {4'h0,temperature[11:8]};
        6'h1e: discover_data_next = temperature[7:0];
        6'h1d: discover_data_next = {4'h0,fwdpwr[11:8]};
        6'h1c: discover_data_next = fwdpwr[7:0];
        6'h1b: discover_data_next = {4'h0,revpwr[11:8]};
        6'h1a: discover_data_next = revpwr[7:0];
        6'h19: discover_data_next = {4'h0,bias[11:8]};
        6'h18: discover_data_next = bias[7:0];
        6'h17: discover_data_next = 8'hd2;          // 0x24: diagnostics follow (gateware/tx/protocol.md)
        6'h16: discover_data_next = diag[23:16];    // 0x25: Ethernet PLL, AD9866 PLL lock losses
        6'h15: discover_data_next = diag[15:8];     // 0x26: speed changes, link drops
        6'h14: discover_data_next = diag[7:0];      // 0x27: TX gain waits, AD9866 start-up sequences
        6'h13: discover_data_next = fg2[23:16];     // 0x28..0x2a: the AD9866 clock against the PHY's crystal (Gray)
        6'h12: discover_data_next = fg2[15:8];
        6'h11: discover_data_next = fg2[7:0];
        6'h00: begin
          discover_data_next = 8'h00;
          if (usethasmi_erase_done | usethasmi_send_more) dbyte_no_next = 6'h00;
          else state_next = START;
        end
        default: discover_data_next = 8'h00;
      endcase
      usethasmi_ack = dbyte_no <= 6'h38;
    end

    // wideband: the block's two descriptor words
    DESC0: begin
      d0_ld = 1'b1; rd_req = 1'b1;
      state_next = DESC1;
    end
    DESC1: begin
      d1_ld = 1'b1; rd_req = 1'b1;
      state_next = WAITW;
    end
    WAITW: begin
      nw_next = wb_words;
      if (~wb_valid | ~run | ~wb_mode) state_next = START;     // (cannot happen while aligned)
      else if (rd_used >= {1'b0, wb_words}) state_next = DREQ;
    end

    DREQ: begin
      plen_next = 11'd24 + {nw, 2'b00};
      udp_tx_length_next = 11'd36 + {nw, 2'b00};
      udp_tx_request = 2'b10;
      obyte_next = 8'h4b;                   // first byte of 'KOD1'
      bc_next = 0; bn_next = 11'd1; bh_next = 1'b1;
      if (udp_tx_enable) state_next = DSEND;
    end

    DSEND: begin
      udp_tx_data = obyte;
      bc_next = bn; bn_next = bn + 11'd1; bh_next = bn < 11'd35;
      if (bh)
        obyte_next = hdr(bn[5:0], wb_mode, dseq, fseq, plen, wb_mode ? wseq : rd_index, nw, d0, d1, stat_h, win_h);
      else begin
        case (bn[1:0])                      // data byte (bn - 36) & 3 = bn & 3
          2'd0: obyte_next = rd_data[7:0];
          2'd1: obyte_next = rd_data[15:8];
          2'd2: obyte_next = rd_data[23:16];
          default: begin obyte_next = rd_data[31:24]; rd_req = 1'b1; end
        endcase
      end
      if (bc == udp_tx_length - 11'd1) begin
        dsent = 1'b1;                       // counters advance after the datagram
        state_next = START;
      end
    end

    // HLS1: lock the fields, send 48 bytes, unlock
    HLOCK: begin
      if (ha_a[1] & ha_b[1]) state_next = HREQ;
    end
    HREQ: begin
      udp_tx_length_next = 11'd48;
      udp_tx_request = 2'b10;
      obyte_next = 8'h48;                   // 'H'
      bc_next = 0; bn_next = 11'd1;
      if (udp_tx_enable) state_next = HSEND;
    end
    HSEND: begin
      udp_tx_data = obyte;
      bc_next = bn; bn_next = bn + 11'd1;
      obyte_next = hbyte;                   // byte bn (hsel was bn a clock ago)
      if (bc == 11'd47) begin
        h_lock_next = 1'b0;
        state_next = HUNLOCK;
      end
    end
    HUNLOCK: begin
      if (~ha_a[1] & ~ha_b[1]) state_next = START;
    end

    default: state_next = START;
  endcase
end

endmodule
