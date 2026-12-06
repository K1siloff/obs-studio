#ifndef OPENGL
#define lessThan(a,b) ((a) < (b))
#define greaterThan(a,b) ((a) > (b))
#endif
uniform float4 iMouse<
string widget_type = "slider";
float minimum=0.0;
float maximum=1000.0;
float step=1.0;
>;
uniform float iFrame;
float4 mainImage(VertData v_in) : TARGET
{
    float2 uv = v_in.uv;
    float2 m = iMouse.xy / uv_size;
    float f = float(iFrame) * elapsed_timeDelta;
    bool2 lt = lessThan(uv, m);
    bool2 gt = greaterThan(uv, m);
    return  float4(lt.x ? 1.0 : 0.0, gt.y ? 1.0 : 0.0, frac(f), 1.0);
}
