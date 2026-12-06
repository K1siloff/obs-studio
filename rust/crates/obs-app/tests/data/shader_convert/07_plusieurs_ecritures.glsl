void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    fragColor = vec4(0.0);
    fragColor.rg = uv;
    fragColor.b += 0.5;
    if (uv.x > 0.5)
        fragColor *= 0.5;
    fragColor.a = 1.0;
}
