#define PI 3.14159
float speed = 2.0, scale = 1.5;
const float k = 0.5;
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }
void mainImage(out vec4 o, in vec2 u)
{
    vec2 p = (u - 0.5 * iResolution.xy) / iResolution.y;
    p *= rot(iTime * speed);
    p = rot(0.3) * p;
    mat2 m = mat2(1.0);
    p = m * p;
    float a = atan(p.y, p.x);
    float b = atan(p.y / p.x);
    o = vec4(vec3(mod(a + b, PI) * scale * k), 1.0);
}
