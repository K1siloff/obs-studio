void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    vec2 m = iMouse.xy / iResolution.xy;
    float f = float(iFrame) * iTimeDelta;
    bvec2 lt = lessThan(uv, m);
    bvec2 gt = greaterThan(uv, m);
    fragColor = vec4(lt.x ? 1.0 : 0.0, gt.y ? 1.0 : 0.0, fract(f), 1.0);
}
