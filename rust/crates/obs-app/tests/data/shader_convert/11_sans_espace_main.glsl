void mainImage(out vec4 c,in vec2 f){vec2 u=f/iResolution.xy;c=vec4(u,0.5+0.5*sin(iTime),1.);}
