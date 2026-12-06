
uniform float now = 2.0;


#define FAST 1

#ifdef FAST 
#define STEPS 8
#endif
float4 mainImage(VertData v_in) : TARGET
{
    float2 uv = v_in.uv;
    return  float4(uv, now, 1.0);
}
