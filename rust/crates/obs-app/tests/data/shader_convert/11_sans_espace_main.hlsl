float4 mainImage(VertData v_in) : TARGET{float2 u=v_in.uv;return float4(u,0.5+0.5*sin(elapsed_time),1.);}
