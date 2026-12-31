#!/usr/bin/env bash
set -eu
prefix=$(cygpath -am "$PWD/prefix")
cd src/x264-0.165.3223+git20250910.0480cb0
bash ./configure --prefix="$prefix" --host=x86_64-w64-mingw32 --enable-static --disable-cli --disable-opencl --disable-avs --disable-swscale --disable-lavf --disable-ffms --disable-gpac --disable-lsmash --bit-depth=8
grep -q '^#define HAVE_MMX 1' config.h
make -j"$JOBS" lib-static
make install-lib-static
