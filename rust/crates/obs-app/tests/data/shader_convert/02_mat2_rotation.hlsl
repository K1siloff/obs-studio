#ifndef OPENGL
#define mat2 float2x2
#define mod(x,y) ((x) - (y) * floor((x) / (y)))
#endif
#define PI 3.14159
uniform float speed = 2.0, scale = 1.5;
const float k = 0.5;
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }
float4 mainImage(VertData v_in) : TARGET
{
    float2 p = ((v_in.uv * uv_size) - 0.5 * uv_size) / uv_size.y;
    p = mul(p, rot(elapsed_time * speed));
    p = rot(0.3) * p;
    mat2 m = mat2(1.0,1.0,1.0,1.0);
    p = mul(m , p);
    float a = atan2(p.y, p.x);
    float b = atan2(p.y , p.x);
    return  float4(float3(mod(a + b, PI) * scale * k), 1.0);
}
