#define R 0.25
float h(float x) { return fract(sin(x) * 43758.5453); }
void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    vec3 a = vec3(R);
    vec3 b = vec3(h(uv.x));
    vec4 c = vec4(uv.x);
    vec2 d = vec2(uv.x + uv.y);
    vec3 e = vec3(length(uv));
    fragColor = vec4(a + b + c.rgb + vec3(d, 0.0) + e, 1.0);
}
