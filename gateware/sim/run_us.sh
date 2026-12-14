#!/bin/sh
# Compile and run the ko_us testbench (iverilog), then check its datagrams.
set -e
cd "$(dirname "$0")"
iverilog -g2012 -o tb_us.vvp tb_us.v ../rtl/ko_us.v 2>&1 | grep -v "sorry\|WARNING" || true
vvp -n tb_us.vvp | grep -v "^VCD\|WARNING" || true
python3 check_us.py us_bytes.txt
