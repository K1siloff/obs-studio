#if 0
float old = 1.0;
#else
float now = 2.0;
#endif
#if 1
#define FAST 1
#elif 0
#define FAST 0
#endif
#if defined(FAST)
#define STEPS 8
#endif
void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord.xy / iResolution.xy;
    fragColor = vec4(uv, now, 1.0);
}
