//#version 300 es
//precision highp float;



float4 mainImage(VertData v_in) : TARGET {
    float2 st = (v_in.uv * uv_size).xy / uv_size;
    float d = distance(st, float2(0.5,0.5));
    float3 col = float3(smoothstep(0.3, 0.29, d),smoothstep(0.3, 0.29, d),smoothstep(0.3, 0.29, d)) * abs(sin(elapsed_time));
    return  float4(col, 1.0);
}
