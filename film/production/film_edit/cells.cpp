#include <cstdio>
#include <cstdlib>
#include <cmath>
#include <algorithm>
#include <fstream>
#include <vector>
#include <string>
#include <cstdint>
using std::vector;
extern "C" {
void* eglGetDisplay(void*);unsigned eglInitialize(void*,int*,int*);unsigned eglBindAPI(unsigned);unsigned eglChooseConfig(void*,const int*,void**,int,int*);void* eglCreatePbufferSurface(void*,void*,const int*);void* eglCreateContext(void*,void*,void*,const int*);unsigned eglMakeCurrent(void*,void*,void*,void*);int eglGetError();
void glEnable(unsigned);void glDisable(unsigned);void glViewport(int,int,int,int);void glClearColor(float,float,float,float);void glClear(unsigned);void glMatrixMode(unsigned);void glLoadIdentity();void glOrtho(double,double,double,double,double,double);void glRotatef(float,float,float,float);void glTranslatef(float,float,float);void glVertexPointer(int,unsigned,int,const void*);void glColorPointer(int,unsigned,int,const void*);void glEnableClientState(unsigned);void glDisableClientState(unsigned);void glDrawArrays(unsigned,int,int);void glReadPixels(int,int,int,int,unsigned,unsigned,void*);void glBegin(unsigned);void glEnd();void glVertex3f(float,float,float);void glColor3f(float,float,float);void glTexCoord2f(float,float);void glBindTexture(unsigned,unsigned);void glGenTextures(int,unsigned*);void glTexParameteri(unsigned,unsigned,int);void glTexImage2D(unsigned,int,int,int,int,int,unsigned,unsigned,const void*);void glPixelStorei(unsigned,int);const unsigned char* glGetString(unsigned);
}
template<typename T> vector<T> load(std::string fn){
 std::ifstream f(fn,std::ios::binary|std::ios::ate); if(!f){fprintf(stderr,"Missing %s\n",fn.c_str());exit(1);}size_t n=f.tellg();vector<T>a(n/sizeof(T));f.seekg(0);f.read((char*)a.data(),n);return a;}
struct Plant{
 vector<float> v; vector<int> layer;
 Plant(std::string s):v(load<float>(s+".geo")),layer(load<int>(s+".layer")){}
 void draw(float h){int faces=0; for(int i=0;i<layer.size()&&i<=h;i++)faces+=layer[i];
 glVertexPointer(3,0x1406,24,v.data());glColorPointer(3,0x1406,24,v.data()+3);glDrawArrays(7,0,4*faces);}
};
double smooth(double x){x=std::clamp(x,0.,1.);return x*x*(3-2*x);}

int main(int ac,char**av){int N=atoi(av[1]),start=atoi(av[2]),frames=atoi(av[3]),w=atoi(av[4]),h=atoi(av[5]);
 setenv("EGL_PLATFORM","surfaceless",1); setenv("LP_NUM_THREADS","2",0);
 auto d=eglGetDisplay(nullptr);if(!eglInitialize(d,nullptr,nullptr)){fprintf(stderr,"EGL init %x\n",eglGetError());return 2;}eglBindAPI(0x30A2);
 int attrs[]={0x3033,1,0x3040,8,0x3024,8,0x3023,8,0x3022,8,0x3025,24,0x3038};
 void* cfg;int count;eglChooseConfig(d,attrs,&cfg,1,&count);int surf[]={0x3057,w,0x3056,h,0x3038};auto s=eglCreatePbufferSurface(d,cfg,surf);int no[]={0x3038};auto c=eglCreateContext(d,cfg,nullptr,no);
 if(!eglMakeCurrent(d,s,s,c)){fprintf(stderr,"GL init %x\n",eglGetError());return 3;}fprintf(stderr,"GL %s\n",glGetString(0x1F01));

 glViewport(0,0,w,h);glEnable(0x0b71);vector<unsigned char> pixels(w*h*3);vector<float> verts;verts.reserve(4096*72);
 for(int k=start;k<start+frames;k++){
 double t=k/(double)(N-1); double e=smooth((t-.08)/.76);
 glClearColor(.051,.087,.096,1);glClear(0x4100);glMatrixMode(0x1701);glLoadIdentity();double span=4.2+33.2*e;double ww=span*w/h;
 glOrtho(-ww*.71,ww*.29,-span*.5,span*.5,-400,400);glMatrixMode(0x1700);glLoadIdentity();glRotatef(27+6*t,1,0,0);glRotatef(-28-30*t,0,1,0);glTranslatef(0,-(.45+6.6*e),0);
 // Thin section-grid on the drafting surface, in cell coordinates.
 glColor3f(.095,.15,.16);glBegin(1);for(int i=-64;i<=64;i+=2){glVertex3f(i,-.044,-64);glVertex3f(i,-.044,64);glVertex3f(-64,-.044,i);glVertex3f(64,-.044,i);}glEnd();
 verts.clear();auto vert=[&](float x,float y,float z,float r,float g,float b){verts.insert(verts.end(),{x,y,z,r,g,b});};
 for(int j=0;j<16;j++)for(int n=0;n<16;n++)for(int i=0;i<16;i++){
 float x=i-7,y=j,z=n-7;bool first=i==7&&j==0&&n==7;
 float radius=sqrtf(x*x+z*z+j*j*1.14f);float weight=first?1:smooth((e*22-radius)/1.6);if(weight<=.001)continue;
 float dist=(.48-.024*e)*weight,alt=(1-weight)*.72+.49f;float Y=y+alt;
 float edge=std::clamp((e*22-radius-1)/3.f,0.,1.);float pulse=1-edge;
 float noise=((i*341u+j*7841u+n*33u)%41)/40.f-.5f;
 float r=.14f+(.013f*j)+.05f*noise,g=.34f+.016f*j+.04f*noise,b=.32f+.014f*j+.04f*noise;
 if(first||((i==15||n==15)&&j==15)){r=.94;g=.64;b=.32;}else{r+=.55*pulse;g+=.16*pulse;b-=.1*pulse;}
 for(int face=0;face<3;face++){float light=face==0?.73f:face==1?1.09f:.48f;
  for(int ci=0;ci<4;ci++){float a=ci<2?-dist:dist,bb=ci==0||ci==3?-dist:dist;
   vert(x+(face==0?dist:a),Y+(face==1?dist:(face==0?a:bb)),z+(face==2?dist:bb),r*light,g*light,b*light);
  }}
 }
 glEnableClientState(0x8074);glEnableClientState(0x8076);glVertexPointer(3,0x1406,24,verts.data());glColorPointer(3,0x1406,24,verts.data()+3);glDrawArrays(7,0,verts.size()/6);glDisableClientState(0x8074);glDisableClientState(0x8076);
 glReadPixels(0,0,w,h,0x1907,0x1401,pixels.data());if(fwrite(pixels.data(),1,pixels.size(),stdout)!=pixels.size())return 4;
 }
}
