#define R 0.25
float h(float x) { return frac(sin(x) * 43758.5453); }
float4 mainImage(VertData v_in) : TARGET
{
    float2 uv = v_in.uv;
    float3 a = float3(R,R,R);
    float3 b = float3(h(uv.x),h(uv.x),h(uv.x));
    float4 c = float4(uv.x,uv.x,uv.x,uv.x);
    float2 d = float2(uv.x + uv.y,uv.x + uv.y);
    float3 e = float3(length(uv),length(uv),length(uv));
    return  float4(a + b + c.rgb + float3(d, 0.0) + e, 1.0);
}
