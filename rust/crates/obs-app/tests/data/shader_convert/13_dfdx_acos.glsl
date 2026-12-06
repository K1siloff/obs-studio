void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    float pi = acos(-1.0);
    float e = length(vec2(dFdx(uv.x), dFdy(uv.y)));
    vec3 c = vec3(sin(uv.x * pi), e, 0.0);
    fragColor = vec4(c, 1.0);
}
