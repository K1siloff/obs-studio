float4 mainImage(VertData v_in) : TARGET
{
    // Normalized pixel coordinates (from 0 to 1)
    float2 uv = v_in.uv;

    // Time varying pixel color
    float3 col = 0.5 + 0.5*cos(elapsed_time+uv.xyx+float3(0,2,4));

    // Output to screen
    return  float4(col,1.0);
}
