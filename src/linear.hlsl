// Authored parameters are converted to transforms in Rust. No intermediate
// clamping between layers; both working surfaces are full FP32.
cbuffer Setup : register(b0) {
    float4 sizes, geo, flags, old, gain, zones, hue, windowUV, masking, keyColor, lutlo, lutscale, finish,
        chroma, levels, coeff, cropBox, border, whites, maskPose, maskSize;
};
Texture2D<float4> src : register(t0);
Texture2D<uint> spans : register(t6);
Texture2D<float4> edits : register(t7);
Texture2D<uint> highlights : register(t5);
Texture2D<float4> prior : register(t1);
Texture2D<float> matte : register(t2);
Texture2D<float> protect : register(t3);
Texture2D<float4> cube : register(t4);
RWTexture2D<float4> dst : register(u0);
float Y(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }
float y20(float3 c) { return dot(c, float3(0.2627, 0.6780, 0.0593)); }
float3 rec709(float3 c) {
    return mul(float3x3(1.660491, -0.587641, -0.07285, -0.12455, 1.1329, -0.00835, -0.018151, -0.100579,
                        1.118730),
               c);
}
float3 rec2020(float3 c) {
    return mul(
        float3x3(0.627404, 0.329283, 0.043313, 0.069097, 0.91954, 0.011363, 0.016391, 0.088013, 0.895596),
        c);
}
float3 decode(float3 c) {
    if (flags.w == 7.) {
        float3 v = (c*65535.-32768.)/32767.;
        return abs(v)*v / max(1e-6,1.-v*v);
    }
    if (flags.w == 4) {
        float3 v = pow(max(c, 0), 32. / 2523.);
        return rec709(pow(max(0, v - 0.8359375) / (18.8515625 - 18.6875 * v), 16384. / 2610.) *
                      (10000. / 203.));
    }
    if (flags.w == 5) {
        float3 v = (c <= 0.5) ? c * c / 3. : (exp((c - 0.55991073) / 0.17883277) + 0.28466892) / 12.;
        return rec709(v * (1000. / 203. * pow(max(y20(v), 0.), 0.2)));
    }
    if (flags.w == 2 || flags.w == 6) {
        c = (c <= 0.04045) ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
        if (flags.w == 6)
            return mul(
                float3x3(1.22494, -0.22494, 0, -0.042057, 1.042057, 0, -0.019638, -0.078636, 1.098274),
                c);
        return c;
    }
    c = pow(max(0, c), 2.4);
    return flags.w == 3 ? rec709(c) : c;
}
float3 keySpace(float3 c) { return max(0., c) / max(1., max(c.x, max(c.y, c.z))); }
float3 encode(float3 c) {
    if (finish.z == 4.)
        c = keySpace(c);
    if (finish.z == 5.)
        return (32768. + 32767.*sign(c)*sqrt(abs(c)/(abs(c)+1.)))/65535.;
    if (finish.z == 2) {
        float3 v = pow(saturate(rec2020(c) * 0.0203), 2610. / 16384.);
        return pow((0.8359375 + 18.8515625 * v) / (1. + 18.6875 * v), 2523. / 32.);
    }
    if (finish.z == 3) {
        float3 v = rec2020(c) * 0.203;
        v = saturate(v * pow(max(1e-8, y20(v)), -1. / 6.));
        return (v <= 1. / 12.) ? sqrt(3. * v)
                               : 0.17883277 * log(max(12. * v - 0.28466892, 1e-10)) + 0.55991073;
    }
    float y = Y(c);
    if (finish.w > 0 && y > 0.62) {
        float u = y - 0.62;
        float l = 0.62 + u / (1. + u / 0.38);
        c *= l / y;
        y = l;
    }
    float lo = min(c.x, min(c.y, c.z)), hi = max(c.x, max(c.y, c.z));
    y = saturate(y);
    float k = 1.;
    if (lo < 0.)
        k = min(k, y / max(1e-8, y - lo));
    if (hi > 1.)
        k = min(k, (1. - y) / max(1e-8, hi - y));
    c = saturate(lerp(y.xxx, c, k));
    float3 p = pow(c, 1. / 2.4);
    return (finish.z == 0 || finish.z == 4) ? ((c <= 0.0031308) ? 12.92 * c : 1.055 * p - 0.055) : p;
}
float3 atCube(uint2 a, float r) { return lerp(cube[a].rgb, cube[a + uint2(1, 0)].rgb, r); }
float3 lookup(float3 x) {
    uint n = (uint)lutlo.w;
    float3 a = clamp((x - lutlo.xyz) * lutscale.xyz, 0., n - 1);
    uint3 v = min((uint3)a, n - 2);
    float3 u = a - v;
    uint2 xy = uint2(v.x + v.y * n, v.z);
    float3 g = lerp(atCube(xy, u.x), atCube(xy + uint2(n, 0), u.x), u.y);
    xy.y++;
    return lerp(g, lerp(atCube(xy, u.x), atCube(xy + uint2(n, 0), u.x), u.y), u.z);
}
float3 blend(float3 a, float3 b);
float3 grade(float3 c, float2 uv, float3 bg) {
    if (old.w > 0.)
        c = (lerp(Y(c).xxx, c, old.z) - 0.18) * old.y + 0.18 + old.x;
    if (hue.w <= 0.)
        return flags.y < 0. ? float3(0., 0., 0.) : c;
    float m = 1.;
    if (windowUV.z > 0.)
        m = smoothstep(0., masking.x, 1. - length((uv - windowUV.xy) * windowUV.zw));
    [branch] if (masking.z > 0.) {
        float2 d = uv * sizes.xy - maskPose.xy;
        float2 p = float2(dot(d, maskPose.zw), d.y * maskPose.z - d.x * maskPose.w) + maskSize.xy * 0.5;
        if (any(p < 0.) || any(p >= maskSize.xy)) m = 0.;
        else {
            p = max(p - 0.5, 0.);
            uint2 i = (uint2)p, j = min(i + 1, (uint2)maskSize.xy - 1);
            float2 f = p - i;
            float a = lerp(matte[i], matte[uint2(j.x,i.y)], f.x);
            float b = lerp(matte[uint2(i.x,j.y)], matte[j], f.x);
            m *= lerp(a,b,f.y) * maskSize.z;
        }
    }
    if (keyColor.w > 0.)
        m *= 1. - smoothstep(0.45, 1., distance(sqrt(keySpace(c)), keyColor.xyz) / keyColor.w);
    if (masking.y > 0)
        m = 1. - m;
    if (flags.y < 0.)
        return (m <= 0.04045 ? m / 12.92 : pow((m + 0.055) / 1.055, 2.4)).xxx;
    m *= hue.w;
    if (m <= 0.)
        return c;
    if (hue.z > 0.) {
        float3 h = sqrt(max(0, c));
        float d = h.r - h.b;
        float k = smoothstep(0., 1., (d - 0.02) * 14.) *
                  smoothstep(0., 1., 1. - abs((h.g - h.b) / max(0.001, d) - 0.39) * 3.2) *
                  smoothstep(0., 1., (h.b - 0.035) * 10.);
        m *= 1. - k * hue.z * 0.78;
    }
    float3 v = c * gain.xyz;
    float y = max(Y(v), 0.00001526);
    float l = gain.w == 0. ? 1. : pow(y / 0.18, gain.w);
    if (any(zones.xyz != 0)) {
        float mid = y / (y + 0.18), low = (1. - mid) * (1. - mid), high = mid * mid;
        l *= exp2(dot(float3(low, 1. - low - high, high), zones.xyz));
    }
    if (hue.y != 0. || zones.w != 1.) {
        float2 d = v.rb - y;
        float a = zones.w * (d.x * hue.x - d.y * hue.y), b = zones.w * (d.x * hue.y + d.y * hue.x);
        v = float3(a, -(a * 0.2126 + b * 0.0722) / 0.7152, b) + y;
    }
    v *= l;
    [branch] if (lutlo.w > 0.) {
        float3 col = lookup(pow(saturate(v), 1. / 2.4));
        v += (pow(max(0., col), 2.4) - saturate(v)) * lutscale.w;
    }
    return lerp(c, blend(bg, v), m);
}
float3 blend(float3 a, float3 b) {
    if (flags.y == 0.)
        return b;
    if (flags.y == 1.)
        return a * b;
    if (flags.y == 2.)
        return a + b - a * b;
    if (flags.y == 3.)
        return a < 0.5 ? 2. * a * b : 1. - 2. * (1. - a) * (1. - b);
    if (flags.y == 4.)
        return a + b;
    if (flags.y == 5.)
        return abs(a - b);
    float3 d = a < 0.25 ? ((16. * a - 12.) * a + 4.) * a : sqrt(max(0, a));
    return b < 0.5 ? a - (1. - 2. * b) * a * (1. - a) : a + (2. * b - 1.) * (d - a);
}
// Native YUV is a single texture. Reconstruct co-sited or centred chroma
// at the original luma grid BEFORE colour conversion and layer transforms.
float4 cubic(float s) {
    float t = s * s, u = t * s;
    return float4(-0.5 * s + t - 0.5 * u, 1. - 2.5 * t + 1.5 * u, 0.5 * s + 2. * t - 1.5 * u,
                  -0.5 * t + 0.5 * u);
}
float2 readUV(int2 i) {
    i += int2(0, sizes.y);
    int2 delta = chroma.x == sizes.x ? int2(0, chroma.y) : int2(chroma.x, 0);
    return float2(src[i].r, src[i + delta].r);
}
float4 pixel(uint2 i) {
    [branch] if (chroma.x == 0.) {
        float4 rgba = src[i];
        [branch] if (whites.x == 2.) {
            uint bits = highlights[i];
            rgba.rgb += float3(uint3(bits,bits >> 10,bits >> 20) & 1023u) / 4096.;
        }
        return rgba;
    }
    float2 p = (float2(i) - chroma.zw) * (chroma.xy / sizes.xy);
    int2 b = int2(floor(p));
    float2 f = frac(p);
    float2 c = 0.;
    [branch] if (!any(f)) c = readUV(b);
    else {
        float4 wx = cubic(f.x), wy = cubic(f.y);
        int2 edge = int2(chroma.xy) - 1;
        [loop] for (int x = 0; x < 4; ++x) {
            if (wx[x] == 0.)
                continue;
            float2 col = 0.;
            [loop] for (int y = 0; y < 4; ++y) {
                if (wy[y] != 0.)
                    col += wy[y] * readUV(clamp(b + int2(x - 1, y - 1), 0, edge));
            }
            c += wx[x] * col;
        }
    }
    c = c * levels.z - levels.w;
    float l = src[i].r * levels.x - levels.y;
    float3 r = l + float3(c.y * coeff.x, c.y * coeff.y + c.x * coeff.w, c.x * coeff.z);
    float3 rgb = floor(saturate(r) * 65535. + 0.5) / 65535.;
    if (whites.x == 1. && l > 1.00001)
        rgb += floor(clamp((r-1.) * 4096., 0., 1023.) + 0.5) / 4096.;
    return float4(rgb,1.);
}
float4 scene(uint2 i) {
    // A missing span, or a hole within one, reads the original texture.
    [branch] if (whites.y != 0.) {
        uint page = spans[uint2(i.x >> 6, i.y)];
        if (page == 0xffffffffu) return float4(0.,0.,0.,0.);
        [branch] if (page != 0u) {
            uint address = ((page-1u)<<6) + (i.x & 63u);
            float4 patch = edits[uint2(address & 1023u, address >> 10)];
            if (patch.a >= 0.) return patch;
        }
    }
    float4 p = pixel(i);
    return float4(decode(p.rgb),p.a);
}
float4 readPremul(uint2 i) {
    float4 v = scene(i);
    return float4(v.rgb * v.a, v.a);
}
[numthreads(16, 16, 1)] void main(uint3 pos : SV_DispatchThreadID) {
    uint2 xy = pos.xy;
    if (any(xy >= sizes.zw))
        return;
    float3 bg = finish.x > 0. ? float3(0, 0, 0) : prior[xy].rgb;
    float2 pt = xy + 0.5;
    float alpha = flags.x;
    if (masking.w > 0.)
        alpha *= 1. - protect[xy];
    float3 v = bg;
    float2 uv = pt / sizes.zw;
    if (flags.z == 0.) {
        float2 d = pt - geo.xy;
        float2 p = float2(dot(d, geo.zw), d.y * geo.z - d.x * geo.w) + sizes.xy * 0.5;
        uv = p / sizes.xy;
        if (any(p < 0.) || any(p >= sizes.xy))
            alpha = 0.;
        else {
            float2 q = max(0., p - 0.5);
            uint2 i = (uint2)q;
            float2 f = q - i;
            [branch] if (!any(f)) {
                float4 val = scene(i);
                v = val.rgb;
                alpha *= val.a;
            }
            else {
                uint2 j = min(i + 1, (uint2)sizes.xy - 1);
                float4 a = lerp(readPremul(i), readPremul(uint2(j.x, i.y)), f.x);
                float4 b = lerp(readPremul(uint2(i.x, j.y)), readPremul(j), f.x);
                float4 val = lerp(a, b, f.y);
                v = val.rgb / max(val.a, 1e-10);
                alpha *= val.a;
            }
        }
    }
    if (border.x>0.) {
        float2 h = 0.5*cropBox.zw*sizes.xy;
        float2 d = abs((uv-cropBox.xy)*sizes.xy-h);
        float sd = border.x>1. ? (1.-length(d/h))*min(h.x,h.y) : min(h.x-d.x,h.y-d.y);
        alpha*=saturate((sd+0.5)/(1.+border.y));
    }
    float coverage=1.;
    if (finish.z==5.) {
        coverage=finish.x>0. ? 0. : prior[xy].a;
        if (flags.z==0.) {
            coverage+=alpha*(1.-coverage);
            alpha/=max(coverage,1e-10);
        }
    }
    if (alpha > 0.) {
        float3 top = grade(v, uv, bg);
        bg = alpha == 1. ? top : lerp(bg, top, alpha);
    }
    if (finish.y > 0.)
        bg = encode(bg);
    if (finish.y == 2.) {
        uint k = (xy.x * 1125928u + xy.y * 97955u) & 0xffffffu;
        float noise = frac(k * (52.9829189 / 16777216.)) - 0.5;
        bg += noise / 255.;
    }
    dst[xy] = float4(bg, coverage);
}
