// Film coordinates use the centers of pixels. Integer source and target
// views avoid implicit sRGB conversion and fixed-function sampler rounding.
Texture2D<uint4> image : register(t0);
RWTexture2D<uint> result : register(u0);
cbuffer Transform : register(b0) {
    double cx, cy, sine, cosine, scale, opacity;
    uint iw, ih, width, height;
    uint background, pointSample, associate, tiled;
    uint4 region;
};
uint pack(uint4 c) {return c.r | (c.g << 8) | (c.b << 16) | (c.a << 24);}
uint4 unpack(uint x) {return uint4(x, x >> 8, x >> 16, x >> 24) & 255;}
double4 interp(double4 a,double4 b,double s) { return a+(b-a)*s; }
// Use the reference compositor's operation order at alpha edges. A
// different premultiplication order can move a half-code rounding tie.
double4 weighted(uint4 value, double share) {
    precise double w = value.a * share;
    return double4(double3(value.rgb) * w, w);
}

// The ungraded 4:2:0 preview is opaque. Project one centre per 16x16
// tile in FP64, then step in signed Q26. At scale >= 1/2 each local
// coordinate stays below 1 + 8*sqrt(2)*2 < 24, inside [-32,32).
groupshared int2 basePixel, phase, stepXY;
static const int unit = 1 << 26;

void startTile(uint2 first) {
    precise double x = (double)first.x + 8.5L - cx;
    precise double y = (double)first.y + 8.5L - cy;
    precise double u = (x*cosine + y*sine)/scale + iw*0.5L - 0.5L;
    precise double v = (y*cosine - x*sine)/scale + ih*0.5L - 0.5L;
    int2 whole = int2(u, v);
    basePixel = whole;
    phase = int2((u-whole.x)*unit, (v-whole.y)*unit);
    stepXY = int2(cosine/scale*unit, sine/scale*unit);
}
bool drawTilePixel(uint2 id, int2 offset) {
    int2 q = phase + offset.x*int2(stepXY.x,-stepXY.y) + offset.y*stepXY.yx;
    int2 p = basePixel + (q >> 26);
    if (any(p < 0) || any(p+1 >= int2(iw,ih))) return false;
    float2 f = float2(q & (unit-1)) * (1.0 / unit);
    precise float3 top = lerp(float3(image[p].rgb), float3(image[p+int2(1,0)].rgb), f.x);
    precise float3 bottom = lerp(float3(image[p+int2(0,1)].rgb), float3(image[p+1].rgb), f.x);
    precise float3 color = lerp(top, bottom, f.y);
    // At most 17 Q26 truncation units per axis and 255 codes per pixel
    // of slope. Allow extra room for float conversion and interpolation.
    // Recompute ambiguous byte rounding and image edges below.
    if (any(abs(frac(color)-0.5) <= 0.001)) return false;
    result[id] = pack(uint4(color+0.5, 255));
    return true;
}
[numthreads(16,16,1)]
void main(uint3 id:SV_DispatchThreadID, uint3 local:SV_GroupThreadID){
    id.xy += region.xy;
    if (tiled) {
        if (!any(local.xy)) startTile(id.xy);
        GroupMemoryBarrierWithGroupSync();
    }
    if(id.x>=region.z || id.y>=region.w)return;
    [branch] if (tiled) {
        if (drawTilePixel(id.xy, int2(local.xy)-8)) return;
    }
    precise double x=(double)id.x+0.5L-cx;
    precise double y=(double)id.y+0.5L-cy;
    precise double u=(x*cosine+y*sine)/scale+iw*0.5L;
    precise double v=(y*cosine-x*sine)/scale+ih*0.5L;
    if(u<0 || v<0 || u>=iw || v>=ih){
        if(!background)result[id.xy]=0xff000000;
        return;
    }
    uint4 src;
    if(pointSample)src=image.Load(int3((int)u,(int)v,0));
    else{
        u=u<0.5L?0:u-0.5L;
        v=v<0.5L?0:v-0.5L;
        int l=(int)u,t=(int)v,r=min(l+1,(int)iw-1),b=min(t+1,(int)ih-1);
        uint4 tl=image.Load(int3(l,t,0)), tr=image.Load(int3(r,t,0));
        uint4 bl=image.Load(int3(l,b,0)), br=image.Load(int3(r,b,0));
        precise double dx=u-l, dy=v-t;
        // A byte is exactly representable. Each FP32 multiply or add in
        // the two lerps costs at most 2^-15 in byte units, including
        // conversion of the two fractional coordinates. Resolve ties
        // and alpha-weighted samples with the original FP64 evaluation.
        precise float4 top=lerp(float4(tl), float4(tr), (float)dx);
        precise float4 bottom=lerp(float4(bl), float4(br), (float)dx);
        precise float4 quick=lerp(top, bottom, (float)dy);
        [branch] if(associate || any(abs(frac(quick)-0.5) < 0.0005)) {
            precise double4 q;
            if(associate) {
                q=weighted(tl,(1.0L-dx)*(1.0L-dy));
                q+=weighted(tr,dx*(1.0L-dy));
                q+=weighted(bl,(1.0L-dx)*dy);
                q+=weighted(br,dx*dy);
                q.rgb/=q.a>1e-6L ? q.a : 1e-6L;
            } else {
                precise double4 a=interp(tl,tr,dx);
                precise double4 z=interp(bl,br,dx);
                q=interp(a,z,dy);
            }
            src=(uint4)(q+0.5L);
        } else {
            src=(uint4)(quick+0.5);
        }
    }
    uint alpha=(uint)(src.a*opacity+0.5L);
    if(alpha>=255) {result[id.xy]=pack(src);return;}
    uint4 base=background?unpack(result[id.xy]):uint4(0,0,0,255);
    uint other=base.a*(255-alpha)/255;
    uint sum=alpha+other;
    result[id.xy]=alpha==0 ? pack(base):pack(uint4((src.rgb*alpha+base.rgb*other)/max(1u,sum),sum));
}
