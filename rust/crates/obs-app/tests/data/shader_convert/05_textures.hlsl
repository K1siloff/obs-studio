#ifndef OPENGL
#endif
uniform texture2d iChannel1;
uniform texture2d iChannel0;
float4 mainImage(VertData v_in) : TARGET
{
    float2 uv = v_in.uv;
    float4 a = image.Sample(textureSampler, uv);
    float4 b = iChannel1.Sample(textureSampler, uv * 2.0);
    float4 c = iChannel0.Sample(textureSampler, int2((v_in.uv * uv_size)), 0);
    float2 s = float2(uv_size);
    return  lerp(a, b, 0.5) + c * 0.1 + float4(s.x * 0.0,s.x * 0.0,s.x * 0.0,s.x * 0.0);
}
