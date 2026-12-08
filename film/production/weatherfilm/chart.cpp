#include <cstdio>
#include <cmath>
#include <algorithm>
#include <vector>
#include <array>
#include <cstdint>
#include <cstring>
using std::min;using std::max;using std::clamp;
constexpr int NX=128,NZ=96,N=NX*NZ, W=1920,H=1080,MW=1200,MH=900,L=60,T=110;
struct Vector{float x,y;};struct Color{float r,g,b;};
Color blend(Color a,Color b,float p){return {a.r+(b.r-a.r)*p,a.g+(b.g-a.g)*p,a.b+(b.b-a.b)*p};}
float lerp(float a,float b,float p){return a+(b-a)*p;}
struct Field{float pressure,cloud,rain,u,v;};
std::vector<uint8_t> base(W*H*3),rgb(base.size()),label(MW*MH*4),clockpic(11*59*65);
std::vector<Field> data(N*91),a(N); std::vector<float> section(91*128*12*3),surf(N*3);
struct Cell{float h,cl,sh,pr,u,v,grad,moist;};
std::vector<Cell> field(N);
unsigned num=28342;float rnd(){num=num*1664525u+1013904223u;return(num>>8)/16777216.f;}
void readfile(const char*file,void*p,size_t size){FILE*f=fopen(file,"rb");if(!f||fread(p,1,size,f)!=size){perror(file);exit(1);}fclose(f);}
constexpr Color stops[]={{34,75,78},{48,149,145},{133,206,146},{230,218,103},{239,124,65},{213,71,69}};
constexpr float levels[]={.1f,.5f,2,5,12,25};
Color raincolor(float q){if(q>=25)return stops[5];int i=0;while(i<4&&q>levels[i+1])i++;return blend(stops[i],stops[i+1],clamp((q-levels[i])/(levels[i+1]-levels[i]),0.f,1.f));}
void px(int x,int y,Color c){if((unsigned)x>=W||(unsigned)y>=H)return;int s=3*(x+W*y);rgb[s]=clamp(c.r,0.f,255.f);rgb[s+1]=clamp(c.g,0.f,255.f);rgb[s+2]=clamp(c.b,0.f,255.f);}
void over(int x,int y,Color c,float a){if((unsigned)x>=W||(unsigned)y>=H)return;auto*p=&rgb[3*(x+W*y)];p[0]+=a*(c.r-p[0]);p[1]+=a*(c.g-p[1]);p[2]+=a*(c.b-p[2]);}
int clampx(int x){return clamp(x,0,NX-1);}int clampz(int z){return clamp(z,0,NZ-1);}
void setup(int f){
 float time=f*90.f/899;int t=min((int)time,89);float m=time-t;
 for(int i=0;i<N;i++){
   Field x=data[t*N+i],y=data[(t+1)*N+i];
   a[i]={lerp(x.pressure,y.pressure,m),lerp(x.cloud,y.cloud,m),lerp(x.rain,y.rain,m),lerp(x.u,y.u,m),lerp(x.v,y.v,m)};
 }
 for(int z=0;z<NZ;z++)for(int x=0;x<NX;x++){
  int i=x+z*NX;auto p=a[i];
  int w=clampx(x-1)+z*NX,e=clampx(x+1)+z*NX,n=clampz(z-1)*NX+x,s=clampz(z+1)*NX+x;
  float h=surf[3*i],sh=clamp((surf[3*w]-surf[3*e]+.65f*(surf[3*n]-surf[3*s]))*.00043f,-1.f,1.f);
  float grad=std::hypot(a[e].pressure-a[w].pressure,a[s].pressure-a[n].pressure)*NX/(2*MW);
  field[i]={h,p.cloud*1000,sh,p.pressure,p.u,p.v,max(.0007f,grad),surf[3*i+2]};
 }
}
void drawmap(){
 for(int y=0;y<MH;y++){
  float fy=(y+.5f)*NZ/MH-.5f;int z=floorf(fy);fy-=z;int z0=clampz(z)*NX,z1=clampz(z+1)*NX;
  for(int x=0;x<MW;x++){
    float fx=(x+.5f)*NX/MW-.5f;int k=floorf(fx);fx-=k;int x0=clampx(k),x1=clampx(k+1);
    int i=z0+x0,j=z0+x1,k0=z1+x0,l=z1+x1;
    auto &f00=field[i],&f10=field[j],&f01=field[k0],&f11=field[l]; 
    auto bil=[&](float s,float t,float u,float v){return lerp(lerp(s,t,fx),lerp(u,v,fx),fy);};
    #define BL(p) bil(f00.p,f10.p,f01.p,f11.p)
    float h=BL(h),shadow=BL(sh),pressure=BL(pr),cloud=BL(cl),grad=BL(grad);
    float rain=bil(a[i].rain,a[j].rain,a[k0].rain,a[l].rain);
    // Actual regional surface relief with the model pressure field overprinted.
    float terr=clamp(h/1600.f,-.45f,1.f);
    Color c={23+terr*11+shadow*9,46+terr*13+shadow*11,48+terr*7+shadow*10};
    float p=(pressure-1013.25f)*.07f;
    if(p>0)c=blend(c,{85,83,53},min(.55f,p));else c=blend(c,{30,50,70},min(.8f,-p));
    c=blend(c,{129,159,151},clamp(cloud*1.02f,0.f,.66f));
    if(rain>.012f)c=blend(c,raincolor(rain),clamp(rain*3.1f,0.f,.97f));
    float band=std::abs(pressure-2.f*nearbyintf(pressure*.5f))/grad;
    c=blend(c,{214,214,175},clamp(1.11f-band,0.f,.51f));
    // Projected coordinate grid in world metres (each ninth drawing cell is 216 km).
    float gx=std::abs((x+.5f)-std::round((x+.5f)/(MW/8.f))*(MW/8.f));
    float gy=std::abs((y+.5f)-std::round((y+.5f)/(MH/6.f))*(MH/6.f));
    if(min(gx,gy)<1.0f)c=blend(c,{168,198,175},.10f);
    if((y==449||y==450)&&x%16<6)c=blend(c,{218,193,132},.50f);
    float grain=(((x*71+y*31+((x^y)*13))&31)/31.f-.5f)*1.5f;
    px(x+L,y+T,{c.r+grain,c.g+grain,c.b+grain});
  }
 }
}
void line(float x0,float y0,float x1,float y1,float alpha){
 int n=max(1,(int)ceilf(std::hypot(x1-x0,y1-y0)*1.3f));
 for(int i=0;i<=n;i++){
  float p=(i+.5f)/(n+1);float x=lerp(x0,x1,p),y=lerp(y0,y1,p);int ix=floorf(x),iy=floorf(y);
  if(ix<0||iy<0||ix>=MW-1||iy>=MH-1)continue;
  float dx=x-ix,dy=y-iy;
  for(int yy=0;yy<2;yy++)for(int xx=0;xx<2;xx++){
    float w=(xx?dx:1-dx)*(yy?dy:1-dy);
    over(L+ix+xx,T+iy+yy,{228,237,213},w*alpha);
  }
 }
}
Vector flow(float x,float y){
 float fx=clamp(x*NX/MW-.5f,0.f,NX-1.01f),fy=clamp(y*NZ/MH-.5f,0.f,NZ-1.01f);
 int ix=floorf(fx),iy=floorf(fy),i=ix+NX*iy;fx-=ix;fy-=iy;
 auto bi=[&](float a,float b,float c,float d){return lerp(lerp(a,b,fx),lerp(c,d,fx),fy);};
 return {bi(a[i].u,a[i+1].u,a[i+NX].u,a[i+NX+1].u),bi(a[i].v,a[i+1].v,a[i+NX].v,a[i+NX+1].v)};
}
struct Trail{float x,y;int phase,dur;};std::array<Trail,920> tracks;
void trackinit(){for(auto&q:tracks){q={rnd()*MW,rnd()*MH,static_cast<int>(rnd()*160),180+int(rnd()*120)};}}
void traces(int f,bool draw){
 // Advection follows 10 km winds in the same world distance and time as the meteorological map.
 float dt=6.f*3600/899.f*MW/(NX*24000.f);
 for(auto &p:tracks){
    float x=p.x,y=p.y;auto w=flow(x,y);
    if(draw){
      float fade=clamp(min(p.phase/25.f,(p.dur-p.phase)/25.f),0.f,1.f);
      float gx=x,gy=y;
      for(int k=0;k<7;k++){auto v=flow(gx,gy);float xx=gx-v.x*.081f,yy=gy-v.y*.081f;
          line(gx,gy,xx,yy,fade*(.53f-.061f*k));gx=xx;gy=yy;}
    }
    p.x+=dt*w.x;p.y+=dt*w.y;p.phase++;
    if(p.x>=MW+2||p.y<0||p.y>=MH||p.phase>p.dur){p.x=rnd()*MW;p.y=rnd()*MH;p.phase=0;}
 }
}
void sectionplot(int f){
 float tm=f*90.f/899;int ti=min((int)tm,89);float blendT=tm-ti;
 for(int yy=0;yy<169;yy++){
  float fy=clamp((1.f-(yy+.5f)/169.f)*12-.5f,0.f,10.9999f);int y=fy;fy-=y;
  for(int xx=0;xx<457;xx++){
    float fx=clamp((xx+.5f)/457*128-.5f,0.f,126.9999f);int x=fx;fx-=x;
    auto sample=[&](int i,int k){return lerp(section[3*(i+1536*ti)+k],section[3*(i+1536*(ti+1))+k],blendT);};
    auto b=[&](int k){int i=x+128*y;return lerp(lerp(sample(i,k),sample(i+1,k),fx),lerp(sample(i+128,k),sample(i+129,k),fx),fy);};
    float cl=b(0),rain=b(1);
    Color c=blend({35,59,63},{25,44,51},1-yy/169.f);
    c=blend(c,{187,200,178},clamp(cl*1800.f,0.f,.92f));
    c=blend(c,{84,186,174},clamp(rain*3500.f,0.f,.83f));
    if(yy==0||yy==84||yy==168)c=blend(c,{174,190,174},.28f);
    px(1331+xx,832+yy,c);
  }
 }
}
void clockdraw(int f){int minute=9*60+20+int(360.f*f/899.f);char t[9];snprintf(t,sizeof t,"%02d:%02d",minute/60,minute%60);
 for(int i=0;i<5;i++){int k=t[i]==':'?10:t[i]-'0';for(int y=0;y<65;y++)for(int x=0;x<59;x++){int a=clockpic[k*59+x+y*59*11];if(a)over(1331+43*i+x,431+y,{230,234,213},a/255.f);}}}
int main(int argc,char**argv){readfile("base.rgb",base.data(),base.size());readfile("labels.rgba",label.data(),label.size());readfile("clock.a",clockpic.data(),clockpic.size());
 readfile("region.bin",data.data(),data.size()*sizeof(Field));readfile("surface.bin",surf.data(),surf.size()*4);readfile("section.bin",section.data(),section.size()*4);
 std::vector<int> labels;
 for(int i=0;i<MW*MH;i++)if(label[4*i+3])labels.push_back(i);
 int first=argc>1?atoi(argv[1]):0,last=argc>2?atoi(argv[2]):899;
 trackinit();for(int f=0;f<=last;f++){setup(f);if(f<first){traces(f,false);continue;}
 rgb=base;drawmap();traces(f,true);sectionplot(f);clockdraw(f);
 for(int i:labels){auto*c=&label[4*i];over(L+i%MW,T+i/MW,{float(c[0]),float(c[1]),float(c[2])},c[3]/255.f);}
 if(first==last)printf("P6\n%d %d\n255\n",W,H);if(fwrite(rgb.data(),1,rgb.size(),stdout)!=rgb.size())return 2;}
}
