#ifndef OPENGL
#define mat3 float3x3
#define mat4 float4x4
#endif
uniform mat3 m3 = {1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0};
float4 mainImage(VertData v_in) : TARGET
{
    float3 p = float3(v_in.uv, 1.0);
    p = mul(m3 , p);
    mat4 m4 = mat4(1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0);
    float4 q = mul(m4 , float4(p, 1.0));
    q = mul(q, mat4(2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0,2.0));
    return  float4(q.xyz * rsqrt(dot(q.xyz, q.xyz)), 1.0);
}
