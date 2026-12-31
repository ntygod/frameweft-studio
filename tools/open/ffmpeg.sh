#!/usr/bin/env bash
set -eu
cd src/FFmpeg-74e4393595
# Use only our package directory. Do not pick up libraries from a user's SDK.
export PKG_CONFIG_LIBDIR="$(cygpath -am ../../prefix/lib/pkgconfig)"
unset PKG_CONFIG_PATH
for p in x264 x265 zimg rubberband ffnvcodec zlib dav1d; do
    pkg-config --modversion "$p"
done
# Editor hardware probes actually feed lavfi color into the null muxer.
# Keep FFmpeg's full native demuxer/decoder/parser sets for user imports.
bash ./configure --prefix=/frameweft --target-os=mingw32 --arch=x86_64 \
    --enable-shared --disable-static --disable-debug --disable-doc --disable-ffplay \
    --enable-gpl --enable-version3 --disable-nonfree --disable-autodetect \
    --disable-network --disable-protocols --enable-protocol=file,pipe,fd,data \
    --disable-devices --enable-indev=lavfi --disable-pthreads --enable-w32threads \
    --pkg-config=pkg-config --pkg-config-flags=--static \
    --extra-ldflags='-static-libgcc -static-libstdc++ -Wl,--no-insert-timestamp' \
    --enable-libx264 --enable-libx265 --enable-libdav1d --enable-zlib \
    --enable-libzimg --enable-librubberband --enable-d3d11va --enable-dxva2 \
    --enable-ffnvcodec --enable-nvdec --enable-nvenc --enable-cuvid \
    --disable-encoders --enable-encoder=libx264,libx265,h264_nvenc,hevc_nvenc,av1_nvenc,aac,pcm_s16le,pcm_f32le,rawvideo,wrapped_avframe,png,mjpeg,flac \
    --disable-muxers --enable-muxer=mp4,mov,ipod,wav,adts,pcm_f32le,pcm_s16le,rawvideo,null,image2,image2pipe,flac \
    --disable-filters --enable-filter=abuffer,abuffersink,buffer,buffersink,format,scale,setsar,fps,setpts,trim,transpose,hflip,vflip,rotate,crop,pad,setparams,zscale,color,null,copy,split,aresample,aformat,atrim,asetpts,rubberband,anull,acopy,asplit,anullsrc,volume,pan,atempo,amix
for component in LIBX264_ENCODER LIBX265_ENCODER LIBDAV1D_DECODER H264_NVENC_ENCODER HEVC_NVENC_ENCODER H264_NVDEC_HWACCEL H264_D3D11VA_HWACCEL LAVFI_INDEV COLOR_FILTER ZSCALE_FILTER RUBBERBAND_FILTER PCM_F32LE_MUXER PCM_S16LE_MUXER IPOD_MUXER AAC_ENCODER; do
    grep -qx "#define CONFIG_${component} 1" config_components.h || { echo "Missing $component"; exit 1; }
done
# makedef places HOSTNAME in an archive name passed to native ar. MSYS and
# the native compiler can use different encodings on localized Windows.
export HOSTNAME=fwbuild
make -j"$JOBS" ffmpeg.exe ffprobe.exe
