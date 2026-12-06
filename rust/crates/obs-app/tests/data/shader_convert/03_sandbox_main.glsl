#ifdef GL_ES
precision highp float;
#endif
uniform float time;
uniform vec2 resolution;
uniform vec2 mouse;
void main()
{
    vec2 pos = gl_FragCoord.xy / resolution.xy;
    float c = sin(pos.x * 10.0 + time) * 0.5 + 0.5;
    gl_FragColor = vec4(c, c * 0.5, 1.0 - c, 1.0);
}
