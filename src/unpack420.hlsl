// Unscaled SDR YUV420P8 with the integer rounding of the x86 scaler.
Texture2D<uint> planeY: register(t0);
Texture2D<uint> planeU: register(t1);
Texture2D<uint> planeV: register(t2);
RWTexture2D<uint4> source: register(u0);
cbuffer Decode: register(b0) {
    int width, height, zero, gain;
    int vr, ub, ug, vg;
};
uint4 rgba(uint2 p, int3 c) {
    int light = (((int)planeY.Load(int3(p,0)) - zero) * gain) >> 13;
    return uint4(clamp(light + c, 0, 255), 255);
}
[numthreads(16,16,1)]
void main(uint3 id:SV_DispatchThreadID){
    uint2 p = 2 * id.xy;
    if(p.x >= (uint)width || p.y >= (uint)height) return;
    int u = (int)planeU.Load(int3(id.xy,0)) - 128;
    int v = (int)planeV.Load(int3(id.xy,0)) - 128;
    int3 value = int3((v * vr) >> 13, ((u * ug) >> 13) + ((v * vg) >> 13), (u * ub) >> 13);
    source[p] = rgba(p, value);
    source[p + uint2(1,0)] = rgba(p + uint2(1,0), value);
    source[p + uint2(0,1)] = rgba(p + uint2(0,1), value);
    source[p + uint2(1,1)] = rgba(p + uint2(1,1), value);
}
