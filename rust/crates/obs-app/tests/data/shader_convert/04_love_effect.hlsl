uniform float amount;
float4 mainImage(VertData v_in) : TARGET
{
    float4 c = image.Sample(textureSampler, v_in.uv);
    float g = dot(c.rgb, float3(0.299, 0.587, 0.114));
    return float4(lerp(c.rgb, float3(g,g,g), amount), c.a) * color;
}
