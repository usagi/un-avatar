// Composited in the output color space, premultiplied alpha.
@group(0) @binding(0) var scene: texture_2d<f32>;
struct Params { phase: vec4f, custom: vec4f }
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var sign_image: texture_2d<f32>;
@group(0) @binding(3) var sign_sampler: sampler;
@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
    return vec4f(f32(i&1u)*4.-1.,f32(i&2u)*2.-1.,0.,1.);
}
fn line(p:vec2f,a:vec2f,b:vec2f)->f32 {
    let d=b-a;
    return length(p-a-d*clamp(dot(p-a,d)/dot(d,d),0.,1.));
}
fn star(p:vec2f)->f32 {
    let a=abs(p);
    return 1.-smoothstep(.85,1.1, a.x+a.y+3.5*a.x*a.y);
}
fn random(cell:vec2f)->f32{
    let p=fract(cell*vec2f(.1031,.11369));
    let h=p+dot(p,p.yx+19.19);
    return fract((h.x+h.y)*h.x);
}
fn costume(q:vec2f,t:f32)->vec4f {
    if max(abs(q.x),abs(q.y))>1.55 {return vec4f(0.);}
    let r=length(q);
    let a=atan2(q.y,q.x+.00001);
    let gold=vec3f(1.,.67,.26);
    let milk=vec3f(1.,.94,.81);
    let rose=vec3f(.96,.28,.38);
    let light=.5+.5*cos(a-t*3.);
    let halo=.26*(1.-smoothstep(.8,1.33,r));
    var col=vec4f(.13,.045,.19,1.)*halo;
    let ring=(1.-smoothstep(.005,.021,abs(r-.98)))*(.23+.75*light);
    col=mix(col,vec4f(gold,1.),ring);
    let face=1.-smoothstep(.84,.86,r);
    col=mix(col,vec4f(mix(vec3f(.045,.022,.094),vec3f(.22,.05,.13),.5+.45*q.y),1.),face*.97);
    // Swing about the hook. A moving highlight follows the pleats.
    let sway=.14*sin(4.*t);
    let u=q+vec2f(0.,.56);
    let v=vec2f(u.x*cos(sway)-u.y*sin(sway),u.x*sin(sway)+u.y*cos(sway))-vec2f(0.,.56);
    let p=vec2f(abs(v.x),v.y);
    let hook=v-vec2f(0.,-.44);
    let arc=select(abs(length(hook)-.115),1.,hook.x<0. && hook.y>0.);
    let wire=min(min(arc,line(v,vec2f(0.,-.33),vec2f(0.,-.25))),min(line(p,vec2f(0.,-.25),vec2f(.48,-.02)),line(p,vec2f(.48,-.02),vec2f(0.,-.02))));
    col=mix(col,vec4f(milk,1.),1.-smoothstep(.023,.04,wire));
    let skirt=p.y-.525+.42*p.x*p.x+.024*cos(26.*p.x);
    let width=.158+.57*max(p.y-.07,0.)+.29*max(.07-p.y,0.);
    let fabric=max(max(p.x-width,skirt),max(-p.y-.155,.016-p.y-1.1*p.x));
    let pleat=.5+.5*cos(28.*p.x/(1.+p.y));
    let silk=mix(rose,vec3f(.51,.26,.81),.5+.5*sin(t*3.2));
    let trim=min(abs(p.y-.075),abs(skirt+.052));
    let dress=mix(silk*(.74+.26*pleat),gold,1.-smoothstep(.014,.032,trim));
    col=mix(col,vec4f(dress,1.),1.-smoothstep(-.01,.01,fabric));
    col=mix(col,vec4f(milk,1.),star((v-vec2f(0.,.075))/.13));
    for(var j=0;j<3;j++){
        let b=t*2.6+f32(j)*2.0944;
        let z=q-vec2f(cos(b),sin(b))*.98;
        col=mix(col,vec4f(milk,1.),star(z/(.15+.06*sin(5.*t+b))));
    }
    return col;
}
@fragment fn fs(@builtin(position) pos:vec4f)->@location(0) vec4f{
    let size=vec2f(textureDimensions(scene));
    let uv=pos.xy/size;
    let fx=params.phase;
    let mode=u32(fx.x);
    let show=fx.y;
    let t=fx.z;
    var src=pos.xy;
    if mode==3u {src.x+=select(1.,-1.,fx.w>.5)*size.x*(1.-show);}
    var c=vec4f(0.);
    if show>0. && src.x>=0. && src.x<size.x {
        c=textureLoad(scene,vec2i(src),0);
    }
    var blend=1.-smoothstep(.0,select(.51,.74,mode==3u),show);
    if mode==0u {
        let y=uv.y-(1.06-1.12*show);
        c*=smoothstep(-.038,.038,y);
        c=vec4f(mix(c.rgb,vec3f(1.,.60,.24)*c.a,1.-smoothstep(.0,.06,abs(y))),c.a);
    } else if mode==1u {
        let grid=pos.xy/max(1.5,size.y/270.);
        let flecks=random(floor(grid));
        let n=.24*flecks+.11*random(floor(grid*.5))+.55*uv.y+.10*(.5+.5*sin(uv.x*29.+uv.y*6.));
        let edge=show*1.26-.13-n;
        c*=smoothstep(-.06,.06,edge);
        c=vec4f(mix(c.rgb,vec3f(1.,.64,.27)*c.a,1.-smoothstep(.01,.08,abs(edge))),c.a);
    } else if mode==2u {
        c*=show;
        blend=1.-show;
    }
    if blend<=0. {return c;}
    let q=(uv-.5)*size/(min(size.x,size.y)*(.138+.052*blend));
    var badge=vec4f(0.);
    if params.custom.x>.5 {
        let dims=vec2f(textureDimensions(sign_image));
        let coord=q*max(dims.x,dims.y)/dims*.5+vec2f(.5);
        if all(coord>=vec2f(0.)) && all(coord<vec2f(1.)) {
            badge=textureSampleLevel(sign_image,sign_sampler,coord,0.)*blend;
        }
    } else {
        badge=costume(q,t)*blend;
    }
    return badge+c*select(1.-badge.a,1.,mode==2u);
}
