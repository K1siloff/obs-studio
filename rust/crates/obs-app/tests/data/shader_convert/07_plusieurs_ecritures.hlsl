float4 mainImage(VertData v_in) : TARGET
{
	float4 fragColor = float4(0.0,0.0,0.0,1.0);

    float2 uv = v_in.uv;
    fragColor = float4(0.0,0.0,0.0,0.0);
    fragColor.rg = uv;
    fragColor.b += 0.5;
    if (uv.x > 0.5)
        fragColor *= 0.5;
    fragColor.a = 1.0;
	return fragColor;
}
