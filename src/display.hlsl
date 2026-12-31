// Resample the already composed SDR canvas before copying it to the CPU.
// The same grid, vertical-first order and weights as preview::region.
Buffer<uint> taps : register(t0);
RWTexture2D<uint> canvas : register(u0);
RWTexture2D<uint> display : register(u1);
uint4 unpack(uint x) {return uint4(x, x >> 8, x >> 16, x >> 24) & 255;}
[numthreads(16,16,1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    display.GetDimensions(w, h);
    if (id.x >= w || id.y >= h) return;
    uint i = 3 * id.x, j = 3 * (w + id.y);
    uint x = taps[i], left = taps[i + 1], right = taps[i + 2];
    uint y = taps[j], top = taps[j + 1], bottom = taps[j + 2];
    precise float4 sum = 0;
    for (uint a = left; a < right; ++a) {
        precise float4 column = 0;
        for (uint b = top; b < bottom; ++b) {
            uint4 pixel = unpack(canvas[uint2(x + a - left, y + b - top)]);
            column += float4(pixel) * asfloat(taps[b]);
        }
        sum += column * asfloat(taps[a]);
    }
    uint4 c = (uint4)(sum + 0.5) * (uint4)(sum >= 0.5);
    display[id.xy] = c.r | (c.g << 8) | (c.b << 16) | (c.a << 24);
}
