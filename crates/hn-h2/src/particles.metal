// Original native expansion code. Input is the post-VS control point stream.
// Dispatch 363 x patchCount. Use each generated indirect argument at +16*p.
#include <metal_stdlib>
using namespace metal;
struct Control {float4 color,uv,desc,extinction,scatter,ambient,world;};
struct Vertex {float4 clip,color,uv,desc,extinction,scatter,diffuse;};
struct View {
    float4 camera,rows[4];
    uint2 lightSize;
    uint domain,shadowCount,inverted;
};
struct Light {float4 origin,color,direction,material,falloff;};
struct Split {float4 rows[4],fit,atlas;};
struct Shadow {Light light;uint count;Split splits[4];};
float4 transform(float3 w,constant float4* rows){
    float4 p=float4(w,1);
    return float4(dot(p,rows[0]),dot(p,rows[1]),dot(p,rows[2]),dot(p,rows[3]));
}
float3 radiance(constant Light& l,float3 p){
    float3 delta=l.origin.xyz-p*l.origin.w;
    float d=dot(delta,delta)*l.origin.w;
    float attenuation=saturate(1-d*d*l.falloff.x);
    float spot=saturate(l.color.w-dot(normalize(delta),l.direction.xyz)*l.direction.w);
    float scale=spot*attenuation;
    return l.color.xyz*(scale*scale/(1+d));
}
float visibility(constant Shadow& s,float3 p,texture2d<float> atlas,sampler smp,bool inverted){
    float3 block=floor(p*5.f),a=p*5.f-block;
    float result=0;
    for(uint i=0;i<8;i++){
        float3 bit=float3(i&1,(i>>1)&1,i>>2);
        float3 world=(block+bit)*0.2f;
        float value=1;
        for(uint k=0;k<min(s.count,4u);k++){
            constant Split& split=s.splits[k];
            float4 q=transform(world,split.rows);
            float3 coord=q.xyz/q.w;
            if(any(coord.xy<=split.fit.xx)||any(coord.xy>=split.fit.yy)||coord.z<=0||coord.z>=.99999f)continue;
            float z=atlas.sample(smp,coord.xy*split.atlas.xy+split.atlas.zw,level(0.f)).r;
            value=inverted?step(z,coord.z):step(coord.z,z);break;
        }
        float3 weight=mix(1-a,a,bit);
        result+=weight.x*weight.y*weight.z*value;
    }
    return result;
}
kernel void h2_particles(device const Control *input [[buffer(0)]],
    device const float4 *weights [[buffer(1)]],constant View& view [[buffer(2)]],
    constant Light *lights [[buffer(3)]],constant Shadow *shadows [[buffer(4)]],
    device Vertex *out [[buffer(5)]],device uint4 *draw [[buffer(6)]],
    texture2d<uint,access::read> indices [[texture(0)]],texture2d<float> atlas [[texture(1)]],
    sampler smp [[sampler(0)]],uint2 tid [[thread_position_in_grid]]){
    device const Control *p=input+3*tid.y;
    float factor=p[0].desc.x;
    uint n=factor>0?uint(min(9.f,ceil(factor))):0;
    uint count=3*((3*n*n)/2),base=363*tid.y;
    if(tid.x==0)draw[tid.y]=uint4(count,1,base,0);
    if(tid.x>=count)return;
    float3 b=weights[n*363+tid.x].xyz;
    Vertex v;
    #define INTERP(f) (p[0].f*b.x+p[1].f*b.y+p[2].f*b.z)
    float3 w=INTERP(world).xyz;
    v.clip=view.domain?transform(w-view.camera.xyz,view.rows):float4(w,1);
    v.color=p[0].color;v.uv=INTERP(uv);v.desc=INTERP(desc);v.desc.x=v.clip.w;
    v.extinction=INTERP(extinction);v.scatter=INTERP(scatter);
    float2 uv=v.clip.xy/v.clip.w*float2(.5f,-.5f)+.5f;
    float3 light=p[0].ambient.xyz;
    if(all(uv>=0)&&all(uv<1)){
        uint4 code=indices.read(uint2(uv*float2(view.lightSize)));
        uint active=(code.b<<24)|(code.g<<16)|(code.r<<8)|code.a;
        while(active){uint id=ctz(active);active&=active-1;light+=radiance(lights[id],w);}
    }
    for(uint i=0;i<min(view.shadowCount,8u);i++){
        light+=radiance(shadows[i].light,w)*visibility(shadows[i],w,atlas,smp,view.inverted!=0);
    }
    v.diffuse=float4(light,0);out[base+tid.x]=v;
}
