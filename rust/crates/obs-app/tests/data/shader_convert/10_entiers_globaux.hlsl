uniform int count = 4;
uniform uint seed = 7u;
uniform bool on = true;
uniform float3 base = {0.2, 0.4, 0.6};
uniform float2 offs = {0.5,0.5};
float4 mainImage(VertData v_in) : TARGET
{
    int2 ip = int2((v_in.uv * uv_size));
    float v = float(ip.x % count) / float(count);
    return  float4(base * v + float3(offs, 0.0), on ? 1.0 : 0.0);
}
