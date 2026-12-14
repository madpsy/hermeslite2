// ko_pack: block-floating-point packer, the kiwi-offload stream format, for up to 15 DDCs.
//
// The output words are exactly those of kiwi-offload's WB_PACK (gateware/stream/wb_pack.v), so kiwi-offload
// clients decode them unchanged:
//   data group  16 words, MSB first: [511:508] tag (DDC), [507:504] exponent e, then S x {I[M-1:0], Q[M-1:0]},
//               zero-padded. Mantissa M per DDC from cfg[21:19]: 0 -> 12 bits (S = 21), 1 -> 10 (25), 2 -> 8 (31),
//               3 -> 14 (18), 4 -> 16 (15). e is the smallest shift that fits the group's largest |I| or |Q|.
//   marker      {tag, 4'hF, epoch[7:0], cfg[23:8]}, {cfg[7:0], 7'd0, cfg[24], tick[47:32]}, tick[31:0], 13 x 0:
//               sent when a DDC leaves reset (a new config), before its first new group; epoch counts releases,
//               tick is the ADC clock at the release.
//   SYNC        {tag, 4'hE, epoch, number of the DDC's next data group[15:0]}, 0, 0, 13 x 0: before the first group
//               after a release and before every group whose number is a multiple of 128.
// A group (or SYNC) is only written when the FIFO has room for all 16 words, else it is dropped whole, so the word
// stream stays group-aligned. Markers wait for room instead of being dropped, and a DDC's groups are dropped while
// its marker waits.
//
// Differences from WB_PACK, none visible in the output: the per-DDC state (sample count, bank, largest magnitude,
// group number) is kept in block RAM with a two-stage read-modify-write (the inputs of one DDC are always far apart);
// the largest magnitude is kept as a bit count rather than an OR mask; the release ticks are stored in the sample
// RAM's spare entries (index 31 of each bank); a marker's cfg word is read from a RAM outside; no snapshots, no
// second (lanes) path, no XADC data in SYNC groups.
//
// Copyright (c) 2026 madpsy. GPL v3 or later. Format and sequencing from kiwi-offload's WB_PACK.

`default_nettype none

module ko_pack #(
    parameter AW = 11                       // FIFO address width (level is AW+1 bits)
) (
    input  wire               clk,
    input  wire               flush,
    input  wire        [14:0] reset,        // per DDC
    input  wire               in_stb,
    input  wire        [3:0]  in_tag,
    input  wire signed [15:0] in_i, in_q,
    input  wire        [15*3-1:0] mcs,      // per DDC: mantissa code, kiwi cfg[21:19]
    output reg         [3:0]  cfg_ra = 0,   // the DDCs' whole cfg words, in a RAM outside: address,
    input  wire        [24:0] cfg_rq,       // and data a clock later
    input  wire        [47:0] ticks,
    input  wire        [AW:0] level,        // FIFO fill (write side)
    output reg                wr_en = 1'b0,
    output reg         [31:0] wr_data = 0,
    output reg                drop = 1'b0   // a data group was dropped (pulse)
);
    localparam N = 15;
    localparam [AW:0] DEPTH = 1 << AW;
    localparam SYK = 7;

    function [4:0] mbits(input [2:0] mc);
        mbits = (mc == 3'd1) ? 5'd10 : (mc == 3'd2) ? 5'd8 : (mc == 3'd3) ? 5'd14 : (mc == 3'd4) ? 5'd16 : 5'd12;
    endfunction
    function [4:0] gsize(input [2:0] mc);
        gsize = (mc == 3'd1) ? 5'd25 : (mc == 3'd2) ? 5'd31 : (mc == 3'd3) ? 5'd18 : (mc == 3'd4) ? 5'd15 : 5'd21;
    endfunction
    function [3:0] topb(input [14:0] m);     // bits needed for a magnitude (0..15)
        integer b;
        begin topb = 0; for (b = 0; b < 15; b = b + 1) if (m[b]) topb = b + 1; end
    endfunction
    function [14:0] mag(input [15:0] x);
        mag = x[14:0] ^ {15{x[15]}};
    endfunction
    function [3:0] expo(input [3:0] top, input [4:0] mb);
        expo = ({1'b0, top} + 5'd1 > mb) ? (top + 4'd1 - mb[3:0]) : 4'd0;
    endfunction

    // ---------------------------------------------------------------- sample RAM {ddc, bank, idx}
    (* ramstyle = "M9K, no_rw_check" *) reg [31:0] sram [0:1023];
    reg [9:0]  s_wa = 0, s_ra = 0;
    reg [31:0] s_wd = 0, s_rq = 0;
    reg        s_we = 1'b0;
    always @(posedge clk) begin
        if (s_we) sram[s_wa] <= s_wd;
        s_rq <= sram[s_ra];
    end
    // ---------------------------------------------------------------- per-DDC state RAM
    // {gnum[15:0], top[3:0], bank, idx[4:0]}
    (* ramstyle = "M9K, no_rw_check" *) reg [25:0] st [0:15];
    reg [3:0]  st_ra = 0, st_wa = 0;
    reg [25:0] st_rq = 0, st_wd = 0;
    reg        st_we = 1'b0;
    always @(posedge clk) begin
        if (st_we) st[st_wa] <= st_wd;
        st_rq <= st[st_ra];
    end
    // ---------------------------------------------------------------- per-(DDC, bank) group info {gnum, top}
    (* ramstyle = "M9K, no_rw_check" *) reg [19:0] gi [0:31];
    reg [4:0]  gi_ra = 0, gi_wa = 0;
    reg [19:0] gi_rq = 0, gi_wd = 0;
    reg        gi_we = 1'b0;
    always @(posedge clk) begin
        if (gi_we) gi[gi_wa] <= gi_wd;
        gi_rq <= gi[gi_ra];
    end

    // ---------------------------------------------------------------- releases, markers
    reg [N-1:0] rst_d = {N{1'b1}};
    wire [N-1:0] rel = rst_d & ~reset;
    reg [N-1:0] fresh = {N{1'b1}};          // state RAM entry to be treated as zero (since reset / flush)
    reg [N-1:0] mk_pend = 0, rel_pend = 0, sy_owed = 0;
    wire [N-1:0] mk_clr, sy_clr;
    reg [N-1:0] sy_set;
    reg [7:0]   epoch [0:N-1];
    reg [47:0]  rel_tick = 0;
    integer d;
    initial for (d = 0; d < N; d = d + 1) epoch[d] = 0;
    reg [3:0] rel_i; reg rel_v;
    always_comb begin
        rel_v = 1'b0; rel_i = 0;
        for (int j = N - 1; j >= 0; j = j - 1) if (rel_pend[j]) begin rel_v = 1'b1; rel_i = j; end
    end

    // ---------------------------------------------------------------- input pipeline
    // p0: in_stb -> read state; p1: state valid -> sample write, state write
    reg        p1_v = 1'b0;
    reg [3:0]  p1_tag = 0;
    reg [31:0] p1_iq = 0;
    reg [3:0]  p1_top = 0;
    reg        p1_fresh = 1'b0;
    always @(posedge clk) begin
        st_ra  <= in_tag;
        p1_v   <= in_stb && !flush && !reset[in_tag];
        p1_tag <= in_tag;
        p1_iq  <= {in_i, in_q};
        p1_top <= (topb(mag(in_i)) > topb(mag(in_q))) ? topb(mag(in_i)) : topb(mag(in_q));
        p1_fresh <= fresh[in_tag];
    end
    // the state RAM's address is registered at p0's end: its data arrives a clock later, at p2
    reg        p2_v = 1'b0;
    reg [3:0]  p2_tag = 0;
    reg [31:0] p2_iq = 0;
    reg [3:0]  p2_top = 0;
    reg        p2_fresh = 1'b0;
    reg [4:0]  p2_gs1 = 5'd20;              // the DDC's group size - 1
    always @(posedge clk) begin
        p2_v <= p1_v && !flush && !reset[p1_tag]; p2_tag <= p1_tag; p2_iq <= p1_iq; p2_top <= p1_top;
        p2_fresh <= p1_fresh && fresh[p1_tag];
        p2_gs1 <= gsize(mcs[p1_tag*3 +: 3]) - 5'd1;
    end
    wire [25:0] cur  = p2_fresh ? 26'd0 : st_rq;
    wire [4:0]  idx  = cur[4:0];
    wire        bank = cur[5];
    wire [3:0]  top0 = cur[9:6];
    wire [15:0] gnum = cur[25:10];
    wire [3:0]  topn = (idx == 5'd0) ? p2_top : ((p2_top > top0) ? p2_top : top0);
    wire        last = (idx == p2_gs1);

    reg [2*N-1:0] pend = 0;
    wire [2*N-1:0] pend_clr;
    reg [2*N-1:0] pend_set;
    reg [2*N-1:0] rst2;
    always_comb for (int j = 0; j < N; j = j + 1) begin rst2[2*j] = reset[j]; rst2[2*j+1] = reset[j]; end
    wire        p2_ok = p2_v && !flush && !reset[p2_tag];
    wire        tick_wr = rel_v && !p2_ok;          // the sample RAM's write port is free: store a release tick
    reg         tick_hi = 1'b0;                     // two writes per release: low word, then high
    always @(posedge clk) begin
        s_we <= 1'b0; st_we <= 1'b0; gi_we <= 1'b0;
        pend_set = 0; sy_set = 0;
        if (p2_ok) begin
            s_wa <= {p2_tag, bank, idx}; s_wd <= p2_iq; s_we <= 1'b1;
            st_wa <= p2_tag; st_we <= 1'b1;
            if (last) begin
                st_wd <= {gnum + 16'd1, 4'd0, ~bank, 5'd0};
                gi_wa <= {p2_tag, bank}; gi_wd <= {gnum, topn}; gi_we <= 1'b1;
                pend_set[{p2_tag, bank}] = 1'b1;
                if (gnum[SYK-1:0] == 0) sy_set[p2_tag] = 1'b1;
            end else
                st_wd <= {gnum, topn, bank, idx + 5'd1};
        end else if (tick_wr) begin
            s_wa <= {rel_i, tick_hi, 5'd31};
            s_wd <= tick_hi ? {16'd0, rel_tick[47:32]} : rel_tick[31:0];
            s_we <= 1'b1;
        end
        if (tick_wr) tick_hi <= ~tick_hi;
        // fresh: set by reset or flush, cleared when the DDC's first sample after it is written
        for (d = 0; d < N; d = d + 1)
            if (flush || reset[d]) fresh[d] <= 1'b1;
            else if (p2_ok && p2_tag == d) fresh[d] <= 1'b0;
        if (flush) pend <= 0;
        else       pend <= (pend | pend_set) & ~pend_clr & ~rst2;
        rst_d <= reset;
        for (d = 0; d < N; d = d + 1) if (rel[d]) epoch[d] <= epoch[d] + 8'd1;
        if (rel != 0 && rel_pend == 0) rel_tick <= ticks;
        rel_pend <= (rel_pend | rel) & ~((tick_wr && tick_hi) ? (15'd1 << rel_i) : 15'd0);
        mk_pend  <= ((mk_pend | rel) & ~mk_clr) & ~(flush ? {N{1'b1}} : 15'd0);
        sy_owed  <= (sy_owed | sy_set | rel) & ~sy_clr;
    end

    // ---------------------------------------------------------------- sequencer
    reg [4:0] pick_c; reg pick_vc;
    always_comb begin
        pick_vc = 1'b0; pick_c = 0;
        for (int j = 2*N - 1; j >= 0; j = j - 1) if (pend[j]) begin pick_vc = 1'b1; pick_c = j; end
    end
    reg [4:0] pick_i = 0;
    reg       pick_q = 1'b0;
    always @(posedge clk) begin pick_q <= pick_vc; pick_i <= pick_c; gi_ra <= pick_c; end
    // gi_rq belongs to pick_i once the pick has been stable for a clock
    // (a valid pick on both clocks: the default pick 0 when nothing is pending must not pass for a stable one)
    reg [4:0] pick_p = 5'h1f;
    reg       pick_qp = 1'b0;
    always @(posedge clk) begin pick_p <= pick_i; pick_qp <= pick_q; end
    wire pick_v = pick_q && pick_qp && pend[pick_i] && (pick_p == pick_i);
    wire [3:0] pd = pick_i[4:1];

    reg room = 1'b0;
    always @(posedge clk) room <= (level <= DEPTH - 48);

    // marker pick, registered (re-checked at the start, so a stale pick is harmless)
    reg [3:0] mk_c; reg mk_vc;
    always_comb begin
        mk_vc = 1'b0; mk_c = 0;
        for (int j = N - 1; j >= 0; j = j - 1)
            if (mk_pend[j] && !rel_pend[j]) begin mk_vc = 1'b1; mk_c = j; end
    end
    reg [3:0] mk_i = 0; reg mk_q = 1'b0;
    always @(posedge clk) begin mk_q <= mk_vc; mk_i <= mk_c; end
    wire mk_v = mk_q && mk_pend[mk_i] && !rel_pend[mk_i] && room;

    reg        busy = 1'b0, mbusy = 1'b0, v1 = 1'b0, v2 = 1'b0, v2b = 1'b0, v3 = 1'b0, fl = 1'b0, issy = 1'b0;
    reg [4:0]  mcnt = 0;
    wire       idle = !flush && !busy && !mbusy && !v1 && !v2 && !v2b && !v3 && !fl;
    wire       start_mk = idle && mk_v;
    assign mk_clr = start_mk ? (15'd1 << mk_i) : 15'd0;
    wire       sy_need  = pick_v && sy_owed[pd] && !mk_pend[pd] && room;
    wire       start_sy = idle && !mk_v && sy_need;
    assign sy_clr = start_sy ? (15'd1 << pd) : 15'd0;
    wire       start = idle && pick_v && !mk_v && !sy_need;
    assign pend_clr = start ? (30'd1 << pick_i) : 30'd0;

    reg [4:0]  cur_g = 0;                   // {ddc, bank}
    reg [4:0]  ri = 0;
    reg [3:0]  e = 0, e1 = 0;
    reg [4:0]  gm = 12, gm1 = 12, gm2 = 12, gs = 21;
    reg        l1 = 1'b0, l2 = 1'b0, l2b = 1'b0, l3 = 1'b0;
    reg [31:0] pk = 0;
    reg [6:0]  pw = 0;
    reg signed [16:0] hi = 0, lo = 0, ta = 0, tb = 0;
    reg [63:0] bb = 0;
    reg [6:0]  nb = 0;
    reg [31:0] sw = 0;                      // a SYNC's first word
    reg [8:0]  mlo = 0;                     // a marker's {cfg[7:0], cfg[24]}
    reg [3:0]  mk_d = 0;

    function signed [16:0] shr(input signed [15:0] x, input [3:0] sh);
        shr = ($signed({x[15], x}) + ((sh == 0) ? 17'sd0 : (17'sd1 <<< (sh - 1)))) >>> sh;
    endfunction
    function [15:0] satal(input signed [16:0] t0, input signed [16:0] hi, input signed [16:0] lo, input [4:0] mb);
        reg signed [16:0] t;
        begin
            t = (t0 > hi) ? hi : (t0 < lo) ? lo : t0;
            case (mb)
                5'd16:   satal = t[15:0];
                5'd14:   satal = {t[13:0], 2'd0};
                5'd10:   satal = {t[9:0], 6'd0};
                5'd8:    satal = {t[7:0], 8'd0};
                default: satal = {t[11:0], 4'd0};
            endcase
        end
    endfunction
    function [31:0] pack2(input [15:0] a, input [15:0] b, input [4:0] mb);
        case (mb)
            5'd16:   pack2 = {a, b};
            5'd14:   pack2 = {a[15:2], b[15:2], 4'd0};
            5'd10:   pack2 = {a[15:6], b[15:6], 12'd0};
            5'd8:    pack2 = {a[15:8], b[15:8], 16'd0};
            default: pack2 = {a[15:4], b[15:4], 8'd0};
        endcase
    endfunction

    wire [2:0] pmc = mcs[pd*3 +: 3];
    wire [4:0] pmb = mbits(pmc);
    reg [63:0] t64;
    reg [6:0]  tn;
    always @(posedge clk) begin
        wr_en <= 1'b0;
        drop  <= 1'b0;
        v1 <= 1'b0; v2 <= 1'b0; v2b <= 1'b0; v3 <= 1'b0; fl <= 1'b0;

        if (flush) begin
            busy <= 1'b0; mbusy <= 1'b0; nb <= 0; bb <= 0;
        end else if (start_mk) begin
            mbusy <= 1'b1; mcnt <= 0; mk_d <= mk_i; issy <= 1'b0;
            cfg_ra <= mk_i;
            s_ra <= {mk_i, 1'b1, 5'd31};                // tick[47:32]
        end else if (start_sy) begin
            mbusy <= 1'b1; mcnt <= 0; issy <= 1'b1;
            sw <= {pd, 4'hE, epoch[pd], gi_rq[19:4]};
        end else if (start) begin
            if (mk_pend[pd] || !room) drop <= 1'b1;
            else begin
                busy <= 1'b1; cur_g <= pick_i; ri <= 0;
                gm <= pmb; gs <= gsize(pmc);
                hi <=  (17'sd1 <<< (pmb - 1)) - 1;
                lo <= -(17'sd1 <<< (pmb - 1));
                e  <= expo(gi_rq[3:0], pmb);
                bb <= {pd, expo(gi_rq[3:0], pmb), 56'd0};
                nb <= 7'd8;
            end
        end

        // marker / SYNC: a clock's wait (the cfg RAM's read), then 16 words, one per clock. A marker's tick comes
        // from the sample RAM: address tick[47:32] at the start, tick[31:0] at mcnt 1; data at mcnt 1..2, 3.
        if (mbusy && !flush) begin
            wr_en <= (mcnt != 5'd0);
            case (mcnt)
                5'd1: begin
                    wr_data <= issy ? sw : {mk_d, 4'hF, epoch[mk_d], cfg_rq[23:8]};
                    mlo <= {cfg_rq[7:0], cfg_rq[24]};
                    if (!issy) s_ra <= {mk_d, 1'b0, 5'd31};
                end
                5'd2: wr_data <= issy ? 32'd0 : {mlo[8:1], 7'd0, mlo[0], s_rq[15:0]};
                5'd3: wr_data <= issy ? 32'd0 : s_rq;
                default: wr_data <= 32'd0;
            endcase
            if (mcnt == 5'd16) mbusy <= 1'b0;
            mcnt <= mcnt + 5'd1;
        end

        // data group: read samples, round to the group exponent, saturate, pack
        if (busy && !flush) begin
            s_ra <= {cur_g, ri};
            v1 <= 1'b1; e1 <= e; gm1 <= gm; l1 <= (ri == gs - 5'd1);
            if (ri == gs - 5'd1) busy <= 1'b0; else ri <= ri + 5'd1;
        end
        if (v1 && !flush) begin v2 <= 1'b1; l2 <= l1; end
        if (v2 && !flush) begin
            ta <= shr(s_rq[31:16], e1); tb <= shr(s_rq[15:0], e1);
            gm2 <= gm1; v2b <= 1'b1; l2b <= l2;
        end
        if (v2b && !flush) begin
            pk <= pack2(satal(ta, hi, lo, gm2), satal(tb, hi, lo, gm2), gm2);
            pw <= {1'b0, gm2, 1'b0};
            v3 <= 1'b1; l3 <= l2b;
        end
        if (v3 && !flush) begin
            t64 = bb | ({pk, 32'd0} >> {nb[6:2], 2'b00});
            tn  = nb + pw;
            if (tn >= 32) begin
                wr_en <= 1'b1; wr_data <= t64[63:32];
                bb <= t64 << 32; nb <= tn - 7'd32;
                if (l3 && tn > 32) fl <= 1'b1;
            end else begin
                bb <= t64; nb <= tn;
                if (l3) fl <= 1'b1;
            end
        end
        if (fl && !flush) begin
            wr_en <= 1'b1; wr_data <= bb[63:32];
            bb <= 0; nb <= 0;
        end
    end
endmodule

`default_nettype wire
