//
//  Hermes Lite: receive-only core for the kiwi-offload stream format (15 DDCs or one 0-30 MHz wideband stream).
//
//  Derived from hermeslite_core.v of Hermes-Lite 2 gateware 74.2 (GPL v2 or later):
//  (C) Steve Haynal KF7O 2014-2019. This RTL originated from www.openhpsdr.org and has been modified to support
//  the Hermes-Lite hardware described at http://github.com/softerhardware/Hermes-Lite2.
//
//  Changes (c) 2026 madpsy: the openHPSDR radio, transmit path, TX/RX IQ FIFOs, HL2LINK and AK4951 support are
//  removed; ko_radio (the receive DSP) and ko_us (the UDP sender) replace radio, usopenhpsdr1 and the FIFOs.
//  The clocks, network, command channel (dsopenhpsdr1), AD9866, control, I2C and flash (ASMI) blocks are as before,
//  with the same instance names (the timing constraints and placements refer to them). ko_diag counts start-up and
//  clock events (PLL lock losses, Ethernet speed changes, link drops, AD9866 SPI waits and start-ups) and measures the
//  AD9866 clock against the PHY's crystal, for discovery; an AD9866 PLL lock loss also stops a transmission (ko_tx).
//
//  This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
//  Public License as published by the Free Software Foundation; either version 3 of the License, or (at your
//  option) any later version. This program is distributed in the hope that it will be useful, but WITHOUT ANY
//  WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
//  GNU General Public License for more details.

module hermeslite_core (
  // Power
  output       pwr_clk3p3                ,
  output       pwr_clk1p2                ,
  output       pwr_envpa                 ,
  output       pwr_envop                 ,
  output       pwr_envbias               ,
  // Ethernet PHY
  input        phy_clk125                ,
  output [3:0] phy_tx                    ,
  output       phy_tx_en                 ,
  output       phy_tx_clk                ,
  input  [3:0] phy_rx                    ,
  input        phy_rx_dv                 ,
  input        phy_rx_clk                ,
  input        phy_rst_n                 ,
  inout        phy_mdio                  ,
  output       phy_mdc                   ,
  // Clock
  inout        clk_sda1                  ,
  inout        clk_scl1                  ,
  // RF Frontend
  output       rffe_ad9866_rst_n         ,
  output [5:0] rffe_ad9866_tx            ,
  input  [5:0] rffe_ad9866_rx            ,
  input        rffe_ad9866_rxsync        ,
  input        rffe_ad9866_rxclk         ,
  output       rffe_ad9866_txquiet_n     ,
  output       rffe_ad9866_txsync        ,
  output       rffe_ad9866_sdio          ,
  output       rffe_ad9866_sclk          ,
  output       rffe_ad9866_sen_n         ,
  input        rffe_ad9866_clk76p8       ,
  output       rffe_rfsw_sel             ,
  output       rffe_ad9866_mode          ,
  output       rffe_ad9866_pga5          ,
  // IO
  output       io_led_run                ,
  output       io_led_tx                 ,
  output       io_led_adc75              ,
  output       io_led_adc100             ,
  //
  output       io_tx_envelope_pwm_out    ,
  output       io_tx_envelope_pwm_out_inv,
  //
  input        io_tx_inhibit             ,
  input        io_id_hermeslite          ,
  input        io_alternate_mac          ,
  //
  inout        io_adc_scl                ,
  inout        io_adc_sda                ,
  inout        io_scl2                   ,
  inout        io_sda2                   ,
  output       io_uart_txd               ,
  input        io_uart_rxd               ,
  output       io_cw_keydown             ,
  input        io_phone_tip              ,
  input        io_phone_ring             ,
  input        io_atu_ack                ,
  output       io_atu_req                ,
  output       pa_inttr                  ,
  output       pa_exttr                  ,
  // AK4951
  output       pa_exttr_clone            , // AK4951 Companion Board V3
  input        io_ptt_in                 , // AK4951 Companion Board V3
  output       i2s_pdn                   ,
  output       i2s_bck                   ,
  output       i2s_lrck                  ,
  input        i2s_miso                  ,
  output       i2s_mosi                  ,
  //
  output       fan_pwm                   ,
  input  [1:0] linkrx                    ,
  output [1:0] linktx                    ,
  output [3:0] debug_out
);


// PARAMETERS
parameter       BOARD = 5;
parameter       IP = {8'd0,8'd0,8'd0,8'd0};
parameter       MAC = {8'h00,8'h1c,8'hc0,8'ha2,8'h13,8'hdd};
parameter       CLK_FREQ = 76800000;
parameter       FAN = 1;
parameter       PSSYNC = 1;
parameter       FAST_LNA = 1;
parameter       EXTENDED_RESP = 1;
parameter       BYPASS_VERSA = 0;
parameter       WIDEBAND = 1;          // include the 0-30 MHz wideband mode
parameter       NDDC = 15;             // DDCs (1..15); discovery reports it as the receiver count
parameter       NFIR = 4;              // FIR copies in ko_radio, ceil(NDDC/4)..4
parameter       SNAP_AW = 0;           // full-band snapshots of 2^(SNAP_AW+1) samples (0: none)

localparam      VERSION_MAJOR = 8'd74;
localparam      VERSION_MINOR = 8'd204; // 74.2xx (hosts take 200+ as kiwi-offload): raised with every release of this image; firmware/gateware.json
localparam      NR = NDDC;

logic   [5:0]   cmd_addr;
logic   [31:0]  cmd_data;
logic           cmd_cnt;
logic           cmd_is_alt;
logic           cmd_resprqst;
logic   [5:0]   ds_cmd_addr;
logic   [31:0]  ds_cmd_data;
logic           ds_cmd_cnt;
logic           ds_cmd_is_alt;
logic   [1:0]   ds_cmd_mask;
logic           ds_cmd_resprqst;
logic           ds_cmd_ptt;
logic           cw_keydown;
logic           ext_ptt;
logic   [7:0]   dseth_tdata;
logic           dsethiq_tvalid, dsethiq_tlast, dsethiq_tuser;
logic           dsethlr_tvalid, dsethlr_tlast;
logic           cmd_rqst_dsopenhpsdr1;
logic           clock_125_mhz_0_deg;
logic           clock_125_mhz_90_deg;
logic           clock_25_mhz;
logic           clock_12p5_mhz;
logic           ethpll_locked;
logic           clock_ethtxint;
logic           clock_ethtxext;
logic           clock_ethrxint;
logic           speed_1gb;
logic           speed_1gb_clksel = 1'b0;
logic           phy_rx_clk_div2 = 1'b0;
logic           ethup;
logic           clk_ad9866;
logic           clk_ad9866_2x;
logic           clk_envelope;
logic           clk_ad9866_slow;
logic           ad9866up;
logic           ad9866_rst;
logic           run, run_sync, run_iosync, run_ad9866sync;
logic           wide_spectrum;
logic           discover_port;
logic           discover_cnt;
logic           discover_rqst_usopenhpsdr1;
logic           dst_unreachable;
logic [ 1:0]    udp_tx_request;
logic [ 7:0]    udp_tx_data;
logic [10:0]    udp_tx_length;
logic           udp_tx_enable;
logic [15:0]    to_port;
logic           broadcast;
logic           udp_rx_active;
logic [ 7:0]    udp_rx_data;
logic           network_state_dhcp, network_state_fixedip;
logic [ 1:0]    network_speed;
logic           phy_connected;
logic           is_ksz9021;
logic [47:0]    local_mac;
logic           cmd_rqst_ad9866;
logic [11:0]    rx_data;
logic           sda1_i, sda1_o, sda1_t, scl1_i, scl1_o, scl1_t;
logic           sda2_i, sda2_o, sda2_t, scl2_i, scl2_o, scl2_t;
logic           sda3_i, sda3_o, sda3_t, scl3_i, scl3_o, scl3_t;
logic           cmd_rqst_io;
logic           clk_ctrl;
logic           rxclip, rxclip_iosync;
logic           rxgoodlvl, rxgoodlvl_iosync;
logic           rxclrstatus, rxclrstatus_ad9866sync;
logic [39:0]    resp;
logic           watchdog_up, watchdog_up_sync;
logic           dsethasmi_erase, dsethasmi_erase_ack;
logic           usethasmi_send_more, usethasmi_erase_done, usethasmi_ack;
logic [13:0]    asmi_cnt = 14'h0000;
logic           dsethasmi_tvalid;
logic  [31:0]   static_ip;
logic  [15:0]   alt_mac;
logic  [ 7:0]   eeprom_config;
logic           hl2_reset;
logic           qmsec_pulse;
logic           msec_pulse, msec_pulse_ethsync;
logic           atu_txinhibit;
logic           clk_i2c_rst;
logic           alt_resp_cnt;
logic           alt_resp_rqst_usopenhpsdr1;
logic [31:0]    resp_data;
logic [ 7:0]    resp_control;
logic [11:0]    temperature;
// TX
logic [47:0]    ticks;
logic           tx_en, tx_tr, tx_oc, tx_lpbk, tx_allowed, tx_temp_ok, tx_inhibit, tx_adc_tgl;
logic           tx_ptt_off, ptt_off_io, pa_exttr_c;
logic [11:0]    tx_dac;
logic [1:0]     atu_inh_s = 2'b00;
logic           tr_iosync;
logic [15:0]    tx_rpos, tx_hw, st_burst, st_pb, en_burst, en_pe;
logic           tx_rp_tgl, st_tgl, st_sched, st_fmt, en_tgl, en_abort, hw_tgl, pkt_tgl, gap_tgl, ovf_tgl, late_tgl;
logic [47:0]    st_tick;
logic           rg_we_a, rg_we_b;
logic [10:0]    rg_a, rg_b;
logic [31:0]    rg_d, rg_q;
logic           hls_lock, hls_ack_a, hls_ack_b, hls_tgl_a;
logic [31:0]    h_seq;
logic [15:0]    h_burst, h_level, h_faults, h_zf, h_late;
logic [7:0]     h_state;
logic [47:0]    h_now, h_kon, h_koff;
logic [ 7:0]    h_in;
logic [ 3:0]    ps_pair;
logic           tx_vna, tx_nco_rst;
logic [31:0]    tx_nco;
logic [11:0]    fwdpwr;
logic [11:0]    revpwr;
logic [11:0]    bias;
logic [ 7:0]    control_dsiq_status;

// Start-up and clock diagnostics, for discovery (ko_diag.v): on the AD9866's clock pin, through either PLL's loss
logic           ad9866_defer_tgl, ad9866_init_tgl;
logic [23:0]    diag_g, fq_g;
logic           ad9866_ck_tgl;
ko_diag diag_i (
  .clk(rffe_ad9866_clk76p8), .eth_locked(ethpll_locked), .ad_locked(ad9866up), .speed_sel(speed_1gb_clksel),
  .link(phy_connected), .defer_tgl(ad9866_defer_tgl), .init_tgl(ad9866_init_tgl), .diag_g(diag_g),
  .clk_ref(clock_125_mhz_0_deg), .ck_tgl(ad9866_ck_tgl), .fq_g(fq_g)
);
logic           ds_pkt_cnt;
logic           hl2link_rst_req;
logic           wb_mode, wb_mode_sync;
logic [31:0]    adc_stat, adc_win;      // ADC peak and clip count, window number (clk_ad9866 domain, every 0.85 ms)
logic           adc_tgl;
logic [31:0]    st_data;
logic [10:0]    st_used;
logic           st_empty, st_req;

assign debug_out = {cmd_rqst_ad9866, 3'b000};

// Unused outputs of the original core: no transmit, no HL2LINK, no AK4951
assign io_tx_envelope_pwm_out     = 1'b0;
assign io_tx_envelope_pwm_out_inv = 1'b0;
assign linktx         = 2'b00;
assign pa_exttr_clone = 1'b0;
assign i2s_pdn        = 1'b0;
assign i2s_bck        = 1'b0;
assign i2s_lrck       = 1'b0;
assign i2s_mosi       = 1'b0;

// No HL2LINK: the command channel is the downstream decoder's
assign cmd_addr     = ds_cmd_addr;
assign cmd_data     = ds_cmd_data;
assign cmd_cnt      = ds_cmd_cnt;
assign cmd_is_alt   = ds_cmd_is_alt;
assign cmd_resprqst = ds_cmd_resprqst;


/////////////////////////////////////////////////////
// Clocks

ethpll ethpll_inst (
    .inclk0   (phy_clk125),   //  refclk.clk
    .c0 (clock_125_mhz_0_deg), // outclk0.clk
    .c1 (clock_125_mhz_90_deg), // outclk1.clk
    .c2 (clk_ctrl), // outclk2.clk
    .c3 (clock_25_mhz),
    .c4 (clock_12p5_mhz),
    .locked (ethpll_locked)
);

always @(posedge clk_ctrl)
  speed_1gb_clksel <= speed_1gb;

altclkctrl #(
    .clock_type("AUTO"),
    //.intended_device_family("Cyclone IV E"),
    //.ena_register_mode("none"),
    //.implement_in_les("OFF"),
    .number_of_clocks(2),
    //.use_glitch_free_switch_over_implementation("OFF"),
    .width_clkselect(1)
    //.lpm_type("altclkctrl"),
    //.lpm_hint("unused")
    ) ethtxint_clkmux_i
(
    .clkselect(speed_1gb_clksel),
    .ena(1'b1),
    .inclk({clock_125_mhz_0_deg,clock_12p5_mhz}),
    .outclk(clock_ethtxint)
);


altclkctrl #(
    .clock_type("AUTO"),
    //.intended_device_family("Cyclone IV E"),
    //.ena_register_mode("none"),
    //.implement_in_les("OFF"),
    .number_of_clocks(2),
    //.use_glitch_free_switch_over_implementation("OFF"),
    .width_clkselect(1)
    //.lpm_type("altclkctrl"),
    //.lpm_hint("unused")
    ) ethtxext_clkmux_i
(
    .clkselect(speed_1gb_clksel),
    .ena(1'b1),
    .inclk({clock_125_mhz_90_deg,clock_25_mhz}),
    .outclk(clock_ethtxext)
);

assign phy_tx_clk = clock_ethtxext;

always @(posedge phy_rx_clk) begin
  phy_rx_clk_div2 <= ~phy_rx_clk_div2;
end

assign clock_ethrxint = speed_1gb_clksel ? phy_rx_clk : phy_rx_clk_div2;

// Infer above as altclkctrl does not map correctly in Quartus for this case
//altclkctrl #(
//    .clock_type("AUTO"),
//    //.intended_device_family("Cyclone IV E"),
//    //.ena_register_mode("none"),
//    //.implement_in_les("OFF"),
//    .number_of_clocks(2),
//    //.use_glitch_free_switch_over_implementation("OFF"),
//    .width_clkselect(1)
//    //.lpm_type("altclkctrl"),
//    //.lpm_hint("unused")
//    ) ethrxint_clkmux_i
//(
//    .clkselect(speed_1gb_clksel),
//    .ena(1'b1),
//    .inclk({phy_rx_clk,phy_rx_clk_div2}),
//    .outclk(clock_ethrxint)
//);


// phy_rst_n will go high after ~50ms due to RC
// ethpll_locked will go high once pll is locked
assign ethup = ethpll_locked & phy_rst_n;

// ethup starts I2C configuration of the Versa
// the PLL may lock twice the frequency changes


ad9866pll ad9866pll_inst (
  .inclk0   (rffe_ad9866_clk76p8),   //  refclk.clk
  .areset   (~ethup),      //   reset.reset
  .c0 (clk_ad9866), // outclk0.clk
  .c1 (clk_ad9866_2x), // outclk1.clk
  .c2 (clk_envelope),
  .c3 (clk_ad9866_slow),
  .locked (ad9866up)
);



/////////////////////////////////////////////////////
// Network

assign local_mac = eeprom_config[6] ? {MAC[47:16],alt_mac} : {MAC[47:2],~io_alternate_mac,MAC[0]};

network network_inst(

  .clock_2_5MHz(clk_ctrl),

  .tx_clock(clock_ethtxint),
  .udp_tx_request(udp_tx_request),
  .udp_tx_length({5'h00,udp_tx_length}),
  .udp_tx_data(udp_tx_data),
  .udp_tx_enable(udp_tx_enable),
  .run(run_sync),
  .port_id(8'h00),

  .rx_clock(clock_ethrxint),
  .to_port(to_port),
  .udp_rx_data(udp_rx_data),
  .udp_rx_active(udp_rx_active),
  .broadcast(broadcast),
  .dst_unreachable(dst_unreachable),

  .eeprom_config(eeprom_config),
  .static_ip(static_ip),
  .local_mac(local_mac),
  .speed_1gb(speed_1gb),
  .network_state_dhcp(network_state_dhcp),
  .network_state_fixedip(network_state_fixedip),
  .network_speed(network_speed),
  .phy_connected(phy_connected),
  .is_ksz9021(is_ksz9021),

  .PHY_TX(phy_tx),
  .PHY_TX_EN(phy_tx_en),
  .PHY_RX(phy_rx),
  .PHY_DV(phy_rx_dv),

  .PHY_MDIO(phy_mdio),
  .PHY_MDC(phy_mdc)
);



///////////////////////////////////////////////
// Downstream ethrxint clock domain

sync_pulse sync_pulse_watchdog (
  .clock(clock_ethrxint),
  .sig_in(watchdog_up),
  .sig_out(watchdog_up_sync)
);

// CDC okay as clock is >2x faster than sig_in domain
sync_one sync_msec_pulse_eth (
  .clock(clock_ethrxint),
  .sig_in(msec_pulse),
  .sig_out(msec_pulse_ethsync)
);

sync_pulse sync_pulse_dsopenhpsdr1 (
  .clock(clock_ethrxint),
  .sig_in(cmd_cnt),
  .sig_out(cmd_rqst_dsopenhpsdr1)
);

// The stock parser sees only datagrams that start with EF (ko_dsgate, in ko_txin.v).
logic ds_rx_valid;
ko_dsgate dsgate_i (.clk(clock_ethrxint), .eth_valid(udp_rx_active), .eth_data(udp_rx_data), .ds_valid(ds_rx_valid));

dsopenhpsdr1 dsopenhpsdr1_i (
  .clk(clock_ethrxint),
  .eth_port(to_port),
  .eth_broadcast(broadcast),
  .eth_valid(ds_rx_valid),
  .eth_data(udp_rx_data),
  .eth_unreachable(dst_unreachable),

  .discover_port(discover_port),
  .discover_cnt(discover_cnt),

  .run(run),
  .wide_spectrum(wide_spectrum),

  .watchdog_up(watchdog_up_sync),

  .msec_pulse(msec_pulse_ethsync),

  .ds_cmd_addr(ds_cmd_addr),
  .ds_cmd_data(ds_cmd_data),
  .ds_cmd_cnt(ds_cmd_cnt),
  .ds_cmd_resprqst(ds_cmd_resprqst),
  .ds_cmd_is_alt(ds_cmd_is_alt),
  .ds_cmd_mask(ds_cmd_mask),
  .ds_cmd_ptt(ds_cmd_ptt),

  .dseth_tdata(dseth_tdata),
  .dsethiq_tvalid(dsethiq_tvalid),
  .dsethiq_tlast(dsethiq_tlast),
  .dsethiq_tuser(dsethiq_tuser),
  .dsethlr_tvalid(dsethlr_tvalid),
  .dsethlr_tlast(dsethlr_tlast),

  .dsethasmi_tvalid(dsethasmi_tvalid),
  .dsethasmi_tlast(),
  .asmi_cnt(asmi_cnt),
  .dsethasmi_erase(dsethasmi_erase),
  .dsethasmi_erase_ack(dsethasmi_erase_ack),

  .ds_pkt_cnt(ds_pkt_cnt),

  .cmd_addr(cmd_addr),
  .cmd_data(cmd_data),
  .cmd_rqst(cmd_rqst_dsopenhpsdr1)
);


///////////////////////////////////////////////
// Upstream ethtxint clock domain

sync sync_inst2(.clock(clock_ethtxint), .sig_in(run), .sig_out(run_sync));
sync sync_wb_mode(.clock(clock_ethtxint), .sig_in(wb_mode), .sig_out(wb_mode_sync));

sync_pulse sync_discover_usopenhpsdr1 (
  .clock(clock_ethtxint),
  .sig_in(discover_cnt),
  .sig_out(discover_rqst_usopenhpsdr1)
);

sync_pulse sync_resp_usopenhpsdr1 (
  .clock(clock_ethtxint),
  .sig_in(alt_resp_cnt),
  .sig_out(alt_resp_rqst_usopenhpsdr1)
);

ko_us #(
  .NR(NR),
  .VERSION_MAJOR(VERSION_MAJOR),
  .VERSION_MINOR(VERSION_MINOR),
  .BOARD(BOARD),
  .CAPS(8'h03)
) usko_i (
  .clk(clock_ethtxint),
  .have_ip(~(network_state_dhcp & network_state_fixedip)), // network_state is on sync 2.5 MHz domain
  .run(run_sync),
  .wb_mode(wb_mode_sync),
  .idhermeslite(io_id_hermeslite),
  .mac(local_mac),
  .discover_port(discover_port),
  .discover_rqst(discover_rqst_usopenhpsdr1),
  .udp_tx_enable(udp_tx_enable),
  .udp_tx_request(udp_tx_request),
  .udp_tx_data(udp_tx_data),
  .udp_tx_length(udp_tx_length),
  .rd_data(st_data),
  .rd_used(st_used),
  .rd_empty(st_empty),
  .rd_req(st_req),
  .static_ip(static_ip),
  .alt_mac(alt_mac),
  .eeprom_config(eeprom_config),
  .watchdog_up(watchdog_up),
  .usethasmi_send_more(usethasmi_send_more),
  .usethasmi_erase_done(usethasmi_erase_done),
  .usethasmi_ack(usethasmi_ack),
  .alt_resp_rqst(alt_resp_rqst_usopenhpsdr1),
  .resp_data(resp_data),
  .resp_control(resp_control),
  .temperature(temperature),
  .fwdpwr(fwdpwr),
  .revpwr(revpwr),
  .bias(bias),
  .adc_stat(adc_stat),
  .adc_win(adc_win),
  .adc_tgl(adc_tgl),
  .hls_tgl_a(hls_tgl_a),
  .hls_tgl_b(pkt_tgl),
  .hls_lock(hls_lock),
  .hls_ack_a(hls_ack_a),
  .hls_ack_b(hls_ack_b),
  .h_seq(h_seq),
  .h_burst(h_burst),
  .h_level(h_level),
  .h_state(h_state),
  .h_atu(8'h00),
  .h_faults(h_faults),
  .h_now(h_now),
  .h_kon(h_kon),
  .h_koff(h_koff),
  .h_in(h_in),
  .h_zf(h_zf),
  .h_late(h_late),
  .diag_g(diag_g),
  .fq_g(fq_g)
);


///////////////////////////////////////////////
// AD9866 clock domain

sync_pulse sync_pulse_ad9866 (
  .clock(clk_ad9866),
  .sig_in(cmd_cnt),
  .sig_out(cmd_rqst_ad9866)
);

sync_pulse sync_rxclrstatus_ad9866 (
  .clock(clk_ad9866),
  .sig_in(rxclrstatus),
  .sig_out(rxclrstatus_ad9866sync)
);

sync sync_run_ad9866 (
  .clock(clk_ad9866),
  .sig_in(run),
  .sig_out(run_ad9866sync)
);

ad9866 #(.FAST_LNA(FAST_LNA)) ad9866_i (
  .clk(clk_ad9866),
  .clk_2x(clk_ad9866_2x),
  .rst(ad9866_rst),
  .tx_data(tx_dac),
  .rx_data(rx_data),
  .tx_en(tx_en & ~tx_lpbk & ~atu_inh_s[1]),
  .cw_on(1'b0),
  .rxclip(rxclip),
  .rxgoodlvl(rxgoodlvl),
  .rxclrstatus(rxclrstatus_ad9866sync),
  .rffe_ad9866_tx(rffe_ad9866_tx),
  .rffe_ad9866_rx(rffe_ad9866_rx),
  .rffe_ad9866_rxsync(rffe_ad9866_rxsync),
  .rffe_ad9866_rxclk(rffe_ad9866_rxclk),
  .rffe_ad9866_txquiet_n(rffe_ad9866_txquiet_n),
  .rffe_ad9866_txsync(rffe_ad9866_txsync),
  .rffe_ad9866_mode(rffe_ad9866_mode),
  .rffe_ad9866_pga5(rffe_ad9866_pga5),
  .cmd_addr(cmd_addr),
  .cmd_data(cmd_data),
  .cmd_rqst(cmd_rqst_ad9866),
  .cmd_ack()
);

ko_radio #(.WIDEBAND(WIDEBAND), .NDDC(NDDC), .NFIR(NFIR), .SNAP_AW(SNAP_AW)) ko_radio_i (
  .clk(clk_ad9866),
  .clk_2x(clk_ad9866_2x),
  .run(run_ad9866sync),
  .rx_data(tx_lpbk ? tx_dac : rx_data),
  .tx_dac(tx_dac),
  .ps_pair(ps_pair),
  .vna(tx_vna),
  .vna_nco(tx_nco),
  .vna_rst(tx_nco_rst),
  .ticks_o(ticks),
  .cmd_addr(cmd_addr),
  .cmd_data(cmd_data),
  .cmd_rqst(cmd_rqst_ad9866),
  .rd_clk(clock_ethtxint),
  .rd_req(st_req),
  .rd_data(st_data),
  .rd_used(st_used),
  .rd_empty(st_empty),
  .wb_mode(wb_mode),
  .adc_stat(adc_stat),
  .adc_win(adc_win),
  .adc_tgl(adc_tgl)
);


///////////////////////////////////////////////
// TX (gateware/tx/protocol.md): HLT1 parsing (Ethernet receive clock), the sample ring, the transmitter (ADC clock)

ko_txin txin_i (
  .clk(clock_ethrxint),
  .eth_port(to_port), .eth_broadcast(broadcast), .eth_valid(udp_rx_active), .eth_data(udp_rx_data),
  .allowed_in(tx_allowed), .rpos_in(tx_rpos), .rp_tgl_in(tx_rp_tgl),
  .we(rg_we_a), .wa(rg_a), .wd(rg_d),
  .st_tgl(st_tgl), .st_burst(st_burst), .st_pb(st_pb), .st_sched(st_sched), .st_tick(st_tick), .st_fmt(st_fmt),
  .en_tgl(en_tgl), .en_burst(en_burst), .en_pe(en_pe), .en_abort(en_abort),
  .hw_tgl(hw_tgl), .hw(tx_hw), .pkt_tgl(pkt_tgl), .gap_tgl(gap_tgl), .ovf_tgl(ovf_tgl), .late_tgl(late_tgl),
  .lock(hls_lock), .ack(hls_ack_b), .h_seq(h_seq), .h_burst(h_burst), .h_zf(h_zf), .h_late(h_late)
);

ko_txring txring_i (
  .clk_a(clock_ethrxint), .we_a(rg_we_a), .addr_a(rg_a), .d_a(rg_d),
  .clk_b(clk_ad9866), .we_b(rg_we_b), .addr_b(rg_b), .q_b(rg_q)
);

always @(posedge clk_ad9866) atu_inh_s <= {atu_inh_s[0], atu_txinhibit};

ko_tx tx_i (
  .clk(clk_ad9866), .ticks(ticks),
  .cmd_addr(cmd_addr), .cmd_data(cmd_data), .cmd_rqst(cmd_rqst_ad9866),
  .st_tgl(st_tgl), .st_burst(st_burst), .st_pb(st_pb), .st_sched(st_sched), .st_tick(st_tick), .st_fmt(st_fmt),
  .en_tgl(en_tgl), .en_burst(en_burst), .en_pe(en_pe), .en_abort(en_abort),
  .hw_tgl(hw_tgl), .hw_in(tx_hw), .pkt_tgl(pkt_tgl), .gap_tgl(gap_tgl), .ovf_tgl(ovf_tgl), .late_tgl(late_tgl),
  .rpos(tx_rpos), .rp_tgl(tx_rp_tgl), .allowed(tx_allowed),
  .rwe(rg_we_b), .ra(rg_b), .rq(rg_q),
  .temp_ok(tx_temp_ok), .ck_tgl(ad9866_ck_tgl), .inhibit(tx_inhibit), .revpwr(revpwr), .adc_tgl(tx_adc_tgl), .key_in(cw_keydown), .ring_in(ext_ptt),
  .tx_en(tx_en), .tr(tx_tr), .oc_tx(tx_oc), .loopback(tx_lpbk), .ptt_off(tx_ptt_off), .ps_pair(ps_pair), .dac(tx_dac),
  .vna(tx_vna), .nco(tx_nco), .nco_rst(tx_nco_rst),
  .lock(hls_lock), .ack(hls_ack_a), .hls_tgl(hls_tgl_a),
  .h_level(h_level), .h_state(h_state), .h_faults(h_faults), .h_now(h_now), .h_kon(h_kon), .h_koff(h_koff),
  .h_in(h_in)
);

///////////////////////////////////////////////
// IO clock domain

sync sync_tr_io (
  .clock(clk_ctrl),
  .sig_in(tx_tr & ~tx_lpbk),
  .sig_out(tr_iosync)
);

// The PTT output (an external amplifier's key) follows T/R as stock's, unless 0x34 [6] holds it off.
sync sync_pttoff_io (
  .clock(clk_ctrl),
  .sig_in(tx_ptt_off),
  .sig_out(ptt_off_io)
);
assign pa_exttr = pa_exttr_c & ~ptt_off_io;

// The OC pins (MCP23008, written by control's I2C on command 0x00): while the TX sequence holds tx_oc, command 0x00
// reaches control with the TX code and GP7 (0x35 [7:0]) in place of the host's RX code; the RX code is back when it
// lets go. 0x00 is also repeated every ms with the code in force, so a write the I2C missed (busy) is retried
// (control writes the pins only when the code changes).
logic [1:0]  oc_tx_s = 2'b00;
logic [31:0] host00 = 32'h0;
logic [7:0]  txoc = 8'h0;
logic [5:0]  ctl_addr = 6'h0;
logic [31:0] ctl_data = 32'h0;
logic        ctl_rqst = 1'b0, ctl_alt = 1'b0, ctl_resp = 1'b0;
function [31:0] oc_sub(input [31:0] d, input tx, input [7:0] oc);
  oc_sub = tx ? {d[31:24], oc[6:0], d[16:14], oc[7], d[12:0]} : d;
endfunction
always @(posedge clk_ctrl) begin
  oc_tx_s <= {oc_tx_s[0], tx_oc};
  ctl_rqst <= 1'b0;
  if (cmd_rqst_io) begin
    if (cmd_addr == 6'h00) host00 <= cmd_data;
    if (cmd_addr == 6'h35) txoc <= cmd_data[7:0];
    ctl_addr <= cmd_addr;
    ctl_data <= (cmd_addr == 6'h00) ? oc_sub(cmd_data, oc_tx_s[1], txoc) : cmd_data;
    ctl_alt  <= cmd_is_alt;
    ctl_resp <= cmd_resprqst;
    ctl_rqst <= 1'b1;
  end else if (msec_pulse) begin
    ctl_addr <= 6'h00;
    ctl_data <= oc_sub(host00, oc_tx_s[1], txoc);
    ctl_alt  <= 1'b0;
    ctl_resp <= 1'b0;
    ctl_rqst <= 1'b1;
  end
end

sync_pulse #(.DEPTH(2)) syncio_cmd_rqst (
  .clock(clk_ctrl),
  .sig_in(cmd_cnt),
  .sig_out(cmd_rqst_io)
);

sync syncio_rxclip (
  .clock(clk_ctrl),
  .sig_in(rxclip),
  .sig_out(rxclip_iosync)
);

sync syncio_rxgoodlvl (
  .clock(clk_ctrl),
  .sig_in(rxgoodlvl),
  .sig_out(rxgoodlvl_iosync)
);

sync syncio_run (
  .clock(clk_ctrl),
  .sig_in(run),
  .sig_out(run_iosync)
);

control #(
  .VERSION_MAJOR(VERSION_MAJOR),
  .UART         (1            ),
  .ATU          (1            ),
  .FAN          (FAN          ),
  .PSSYNC       (PSSYNC       ),
  .CW           (1            ),   // stock's basic key jack: tip = key, ring = PTT (to ko_tx, not T/R)
  .FAST_LNA     (FAST_LNA     ),
  .AK4951       (0            ),
  .EXTENDED_RESP(EXTENDED_RESP),
  .BYPASS_VERSA (BYPASS_VERSA )
) control_i (

  // Internal
  .clk                (clk_ctrl                   ),
  .clk_ad9866         (clk_ad9866                 ), // Just for measurement
  .clk_125            (clock_125_mhz_0_deg        ),
  .clk_slow           (clk_ad9866_slow            ),
  
  .ethup              (ethup                      ),
  .have_dhcp_ip       (~network_state_dhcp        ),
  .have_fixed_ip      (~network_state_fixedip     ),
  .network_speed      (network_speed              ),
  .is_ksz9021         (is_ksz9021                 ),
  .ad9866up           (ad9866up                   ),
  
  .rxclip             (rxclip_iosync              ),
  .rxgoodlvl          (rxgoodlvl_iosync           ),
  .rxclrstatus        (rxclrstatus                ),
  .run                (run_iosync                 ),
  .slave_link_running (1'b0                       ),
  
  .dsiq_status        (8'h00                      ),
  .dsiq_sample        (                           ),
  
  .cmd_addr           (ctl_addr                   ),
  .cmd_data           (ctl_data                   ),
  .cmd_rqst           (ctl_rqst                   ),
  .cmd_is_alt         (ctl_alt                    ),
  .cmd_requires_resp  (ctl_resp                   ),
  
  .atu_txinhibit      (atu_txinhibit              ),
  .tx_on              (tr_iosync                  ),
  .cw_on              (1'b0                       ),
  .cw_keydown         (cw_keydown                 ),
  .ext_pttout         (ext_ptt                    ),
  
  
  .msec_pulse         (msec_pulse                 ),
  .qmsec_pulse        (qmsec_pulse                ),
  
  .resp_rqst          (1'b0                       ),
  .resp               (resp                       ),
  
  .static_ip          (static_ip                  ),
  .alt_mac            (alt_mac                    ),
  .eeprom_config      (eeprom_config              ),
  
  // External
  .rffe_rfsw_sel      (rffe_rfsw_sel              ),
  
  // AD9866
  .rffe_ad9866_rst_n  (rffe_ad9866_rst_n          ),
  
  .rffe_ad9866_sdio   (rffe_ad9866_sdio           ),
  .rffe_ad9866_sclk   (rffe_ad9866_sclk           ),
  .rffe_ad9866_sen_n  (rffe_ad9866_sen_n          ),
  
  // Power
  .pwr_clk3p3         (pwr_clk3p3                 ),
  .pwr_clk1p2         (pwr_clk1p2                 ),
  .pwr_envpa          (pwr_envpa                  ),
  .pwr_envop          (pwr_envop                  ),
  .pwr_envbias        (pwr_envbias                ),
  
  .sda1_i             (sda1_i                     ),
  .sda1_o             (sda1_o                     ),
  .sda1_t             (sda1_t                     ),
  .scl1_i             (scl1_i                     ),
  .scl1_o             (scl1_o                     ),
  .scl1_t             (scl1_t                     ),
  
  .sda2_i             (sda2_i                     ),
  .sda2_o             (sda2_o                     ),
  .sda2_t             (sda2_t                     ),
  .scl2_i             (scl2_i                     ),
  .scl2_o             (scl2_o                     ),
  .scl2_t             (scl2_t                     ),
  
  .sda3_i             (sda3_i                     ),
  .sda3_o             (sda3_o                     ),
  .sda3_t             (sda3_t                     ),
  .scl3_i             (scl3_i                     ),
  .scl3_o             (scl3_o                     ),
  .scl3_t             (scl3_t                     ),
  
  // IO
  .io_led_run         (io_led_run                 ),
  .io_led_tx          (io_led_tx                  ),
  .io_led_adc75       (io_led_adc75               ),
  .io_led_adc100      (io_led_adc100              ),
  
  .io_tx_inhibit      (io_tx_inhibit              ),
  .tx_inhibit_o       (tx_inhibit                 ),
  .temp_ok_o          (tx_temp_ok                 ),
  .adc_tgl_o          (tx_adc_tgl                 ),
  
  .io_uart_txd        (io_uart_txd                ),
  //.io_uart_txd        (                      ),
  .io_cw_keydown      (io_cw_keydown              ),
  
  .io_phone_tip       (io_phone_tip               ),
  .io_phone_ring      (io_phone_ring              ),
  
  .io_atu_ack         (io_atu_ack                 ),
  .io_atu_req         (io_atu_req                 ),
  
  // PA
  .pa_inttr           (pa_inttr                   ),
  .pa_exttr           (pa_exttr_c                 ),
  
  .hl2_reset          (hl2_reset                  ),
  
  .fan_pwm            (fan_pwm                    ),
  
  .ad9866_rst         (ad9866_rst                 ),
  
  .clk_i2c_rst        (clk_i2c_rst                ),
  .io_ptt_in          (io_ptt_in                  ),
  
  .alt_resp_cnt       (alt_resp_cnt               ),
  .resp_data          (resp_data                  ),
  .resp_control       (resp_control               ),
  .temp               (temperature                ),
  .fwdpwr             (fwdpwr                     ),
  .revpwr             (revpwr                     ),
  .bias               (bias                       ),
  .control_dsiq_status(control_dsiq_status        ),
  .ad9866_defer_tgl   (ad9866_defer_tgl           ),
  .ad9866_init_tgl    (ad9866_init_tgl            ),
  
  .hl2link_rst_req    (hl2link_rst_req            ),
  .hl2link_rst_ack    (hl2link_rst_req            ),
  
  .debug              (16'h0000                   )  //(debug                      )
);
assign scl1_i = clk_scl1;
assign clk_scl1 = scl1_t ? 1'bz : scl1_o;
assign sda1_i = clk_sda1;
assign clk_sda1 = sda1_t ? 1'bz : sda1_o;

assign scl2_i = io_scl2;
assign io_scl2 = scl2_t ? 1'bz : scl2_o;
assign sda2_i = io_sda2;
assign io_sda2 = sda2_t ? 1'bz : sda2_o;

assign scl3_i = io_adc_scl;
assign io_adc_scl = scl3_t ? 1'bz : scl3_o;
assign sda3_i = io_adc_sda;
assign io_adc_sda = sda3_t ? 1'bz : sda3_o;


localparam ASMII = 1;
generate case (ASMII)

  1: begin: INCLUDEASMII
    logic [ 7:0]    asmi_data;
    logic [ 9:0]    asmi_rx_used;
    logic           asmi_rdreq;
    logic           asmi_reconfig;

    asmi_fifo asmi_fifo_i (
      .wrclk (clock_ethrxint),
      .wrreq(dsethasmi_tvalid),
      .data (dseth_tdata),
      .rdreq (asmi_rdreq),
      .rdclk (clk_ctrl),
      .q (asmi_data),
      .rdusedw(asmi_rx_used),
      .aclr(1'b0)
    );

    asmi_interface asmi_interface_i (
      .clock(clk_ctrl),
      .busy(),
      .erase(dsethasmi_erase),
      .erase_ACK(dsethasmi_erase_ack),
      .IF_Rx_used(asmi_rx_used),
      .rdreq(asmi_rdreq),
      .IF_PHY_data(asmi_data),
      .erase_done(usethasmi_erase_done),
      .erase_done_ACK(usethasmi_ack),
      .send_more(usethasmi_send_more),
      .send_more_ACK(usethasmi_ack),
      .num_blocks(asmi_cnt),
      .NCONFIG(asmi_reconfig)
    );

    remote_update remote_update_i (
      .clk(clk_ctrl),
      .rst(~ethpll_locked),
      .reboot(asmi_reconfig | hl2_reset),
      .factory( (~io_phone_tip & ~io_phone_ring) )
    );

  end

  default: begin: NOASMII

    assign usethasmi_erase_done = 1'b0;
    assign usethasmi_send_more = 1'b0;
    assign dsethasmi_erase_ack = 1'b1;

  end
endcase
endgenerate


endmodule
