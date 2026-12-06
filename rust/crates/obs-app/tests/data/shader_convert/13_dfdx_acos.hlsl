float4 mainImage(VertData v_in) : TARGET
{
    float2 uv = v_in.uv;
    float pi = 3.14159265359;
    float e = length(float2(ddx(uv.x), ddy(uv.y)));
    float3 c = float3(sin(uv.x * pi), e, 0.0);
    return  float4(c, 1.0);
}
