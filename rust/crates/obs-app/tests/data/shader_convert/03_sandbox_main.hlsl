#ifdef GL_ES
//precision highp float;
#endif

uniform float2 resolution;
uniform float2 mouse;
float4 mainImage(VertData v_in) : TARGET
{
    float2 pos = (v_in.uv * uv_size).xy / resolution.xy;
    float c = sin(pos.x * 10.0 + elapsed_time) * 0.5 + 0.5;
    return  float4(c, c * 0.5, 1.0 - c, 1.0);
}
