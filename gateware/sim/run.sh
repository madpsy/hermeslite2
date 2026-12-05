#!/bin/sh
# Compile and run the ko_radio testbench (iverilog), then decode the words. Usage: sim/run.sh [mode: 0 DDCs, 1 wideband, 2/3 filter delay] [us]
set -e
cd "$(dirname "$0")"
ln -sf ../hl2/rtl/nco/sincos_coarse.txt ../hl2/rtl/nco/sin_fine.txt .
iverilog -g2012 2>/dev/null -o tb_radio.vvp -I ../rtl tb_radio.v models.v ../rtl/ko_radio.v ../rtl/ko_s1.v ../rtl/ko_cic_engine.v \
  ../rtl/ko_fir.v ../rtl/ko_pack.v ../rtl/ko_wb.v ../hl2/rtl/nco/mix2.v ../hl2/rtl/nco/nco2.v ../hl2/rtl/nco/sincos.v \
  ../hl2/rtl/nco/coarserom.v ../hl2/rtl/nco/finerom.v ../hl2/rtl/primitives/intel/multipliers.v
MODE=${1:-0}; US=${2:-2000}
vvp -n tb_radio.vvp +mode=$MODE +us=$US $SIMARGS 2>&1 | grep -v "^VCD\|WARNING"
case $MODE in
  0) python3 ../tools/kodecode.py words.txt ;;
  2) python3 ../tools/kodelay.py words.txt ;;
  3) python3 ../tools/kodelay.py words.txt --imp 46061 ;;
  *) python3 ../tools/kodecode.py words.txt --wb ;;
esac
