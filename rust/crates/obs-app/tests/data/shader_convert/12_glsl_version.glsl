#version 300 es
precision highp float;
out vec4 outColor;
uniform float u_time;
uniform vec2 u_resolution;
void main() {
    vec2 st = gl_FragCoord.xy / u_resolution;
    float d = distance(st, vec2(0.5));
    vec3 col = vec3(smoothstep(0.3, 0.29, d)) * abs(sin(u_time));
    outColor = vec4(col, 1.0);
}
