#include <stdio.h>
#include <stddef.h>
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libswscale/swscale.h>
#define P(t,f) printf(#t "." #f "=%zu\n",offsetof(t,f))
int main(void){
P(AVFormatContext,streams);P(AVFormatContext,start_time);P(AVFormatContext,nb_streams);P(AVStream,time_base);P(AVStream,codecpar);P(AVStream,start_time);P(AVStream,duration);P(AVStream,avg_frame_rate);P(AVStream,nb_frames);
P(AVCodecParameters,codec_id);P(AVCodecParameters,format);P(AVCodecParameters,width);P(AVCodecParameters,height);
P(AVPacket,pts);P(AVPacket,dts);P(AVPacket,stream_index);P(AVPacket,flags);P(AVPacket,duration);P(AVPacket,pos);
P(AVFrame,data);P(AVFrame,linesize);P(AVFrame,width);P(AVFrame,height);P(AVFrame,format);P(AVFrame,pts);P(AVFrame,best_effort_timestamp);P(AVFrame,duration);P(AVFrame,color_range);P(AVFrame,colorspace);
P(AVCodecContext,thread_count);P(AVCodecContext,pkt_timebase);P(AVCodecContext,skip_frame);
printf("rgba=%d yuv420=%d nv12=%d bic=%d codec=%d %d delay=%d err=%d %d\n",AV_PIX_FMT_RGBA,AV_PIX_FMT_YUV420P,AV_PIX_FMT_NV12,SWS_BICUBIC,AV_CODEC_ID_H264,AV_CODEC_ID_HEVC,AVDISCARD_NONREF,AVERROR(EAGAIN),AVERROR_EOF);
P(AVCodecContext,hw_device_ctx);P(AVCodecContext,get_format);P(AVCodecContext,extra_hw_frames);P(AVStream,disposition);
printf("cuda=%d device=%d\n",AV_PIX_FMT_CUDA,AV_HWDEVICE_TYPE_CUDA);
P(AVFrame,nb_samples);P(AVFrame,sample_rate);P(AVFrame,ch_layout);P(AVFrame,extended_data);P(AVFrame,buf);P(AVChannelLayout,nb_channels);
printf("audio=%d float=%d layout=%zu\n",AVMEDIA_TYPE_AUDIO,AV_SAMPLE_FMT_FLT,sizeof(AVChannelLayout));
return 0;}
