// Strip unused alpha and rearrange the already transfer-encoded 16-bit
// channels for FFmpeg. Four adjacent pixels share one store per plane.
cbuffer Grid : register(b0) { uint4 unused; };
Texture2D<float4> source : register(t0);
RWTexture2D<float4> planes : register(u0);
[numthreads(16,16,1)]
void main(uint3 p : SV_DispatchThreadID) {
    uint w,h;
    source.GetDimensions(w,h);
    uint2 q=p.xy;
    if(q.x*4>=w || q.y>=h) return;
    uint2 i=uint2(q.x*4,q.y);
    float3 a=source[i].rgb, b=source[i+uint2(1,0)].rgb;
    float3 c=source[i+uint2(2,0)].rgb, d=source[i+uint2(3,0)].rgb;
    planes[q]=float4(a.g,b.g,c.g,d.g);
    planes[q+uint2(0,h)]=float4(a.b,b.b,c.b,d.b);
    planes[q+uint2(0,h*2)]=float4(a.r,b.r,c.r,d.r);
}
