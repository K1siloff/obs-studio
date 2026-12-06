int count = 4;
uint seed = 7u;
bool on = true;
vec3 base = vec3(0.2, 0.4, 0.6);
vec2 offs = vec2(0.5);
void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    ivec2 ip = ivec2(fragCoord);
    float v = float(ip.x % count) / float(count);
    fragColor = vec4(base * v + vec3(offs, 0.0), on ? 1.0 : 0.0);
}
