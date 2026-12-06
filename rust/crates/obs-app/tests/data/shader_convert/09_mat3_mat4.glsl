mat3 m3 = mat3(1.0);
void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec3 p = vec3(fragCoord / iResolution.xy, 1.0);
    p = m3 * p;
    mat4 m4 = mat4(1.0);
    vec4 q = m4 * vec4(p, 1.0);
    q *= mat4(2.0);
    fragColor = vec4(q.xyz * inversesqrt(dot(q.xyz, q.xyz)), 1.0);
}
