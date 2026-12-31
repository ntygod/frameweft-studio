// Same triangle filter, rounded RGBA8 display samples and pixel centres
// as preview::region. This runs after the screen transform and dither.
// No HDR or floating-point output passes through this shader.
cbuffer Grid : register(b0) { float2 source, target; };
Texture2D<float4> image : register(t0);
RWTexture2D<float4> small : register(u0);
[numthreads(16,16,1)]
void main(uint3 pos : SV_DispatchThreadID) {
    if (any(pos.xy >= (uint2)target)) return;
    precise float2 step = source / target;
    precise float2 mid = (pos.xy + 0.5) * step - 0.5;
    float2 radius=max(step,1.);
    int2 lo=max(0,int2(floor(mid + 0.5 - radius)));
    int2 hi=min(int2(source),int2(ceil(mid + 0.5 + radius)));
    precise float sx=0., sy=0.;
    int x,y;
    for(x=lo.x;x<hi.x;++x) sx+=max(0.,1.-abs((x-mid.x)/radius.x));
    for(y=lo.y;y<hi.y;++y) sy+=max(0.,1.-abs((y-mid.y)/radius.y));
    precise float3 rgb=0.;
    for (x=lo.x;x<hi.x;++x) {
        precise float3 columnRGB=0.;
        for(y=lo.y;y<hi.y;++y) {
            precise float f=max(0.,1.-abs((y-mid.y)/radius.y))/sy;
            columnRGB+=round(image[int2(x,y)].rgb*255.)*f;
        }
        rgb+=columnRGB*(max(0.,1.-abs((x-mid.x)/radius.x))/sx);
    }
    small[pos.xy]=float4(floor(rgb+0.5)/255.,1.);
}
