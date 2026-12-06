void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    vec4 a = texture(iChannel0, uv);
    vec4 b = texture(iChannel1, uv * 2.0);
    vec4 c = texelFetch(iChannel0, ivec2(fragCoord), 0);
    vec2 s = vec2(textureSize(iChannel1, 0));
    fragColor = mix(a, b, 0.5) + c * 0.1 + vec4(s.x * 0.0);
}
