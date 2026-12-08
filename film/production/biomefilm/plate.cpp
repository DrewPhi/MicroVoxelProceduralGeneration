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

extern "C" {void glGenBuffers(int,unsigned*); void glBindBuffer(unsigned,unsigned);void glBufferData(unsigned,long,const void*,unsigned);}
int main(int ac,char**av){std::string label=av[1];int N=atoi(av[2]),start=atoi(av[3]),frames=atoi(av[4]),w=atoi(av[5]),h=atoi(av[6]);int size,height,ground,nq;std::ifstream(label+".params")>>size>>height>>ground>>nq;
 setenv("EGL_PLATFORM","surfaceless",1); setenv("LP_NUM_THREADS","2",0);
 auto d=eglGetDisplay(nullptr);if(!eglInitialize(d,nullptr,nullptr)){fprintf(stderr,"EGL init %x\n",eglGetError());return 2;}eglBindAPI(0x30A2);
 int attrs[]={0x3033,1,0x3040,8,0x3024,8,0x3023,8,0x3022,8,0x3025,24,0x3038};
 void* cfg;int count;eglChooseConfig(d,attrs,&cfg,1,&count);int surf[]={0x3057,w,0x3056,h,0x3038};auto s=eglCreatePbufferSurface(d,cfg,surf);int no[]={0x3038};auto c=eglCreateContext(d,cfg,nullptr,no);
 if(!eglMakeCurrent(d,s,s,c)){fprintf(stderr,"GL init %x\n",eglGetError());return 3;}fprintf(stderr,"GL %s\n",glGetString(0x1F01));

 vector<float> model=load<float>(label+".geo"); // Keep the three front surface orientations for this orbit.
 vector<float> buffer; buffer.reserve(model.size()/2); float centre=0;
 for(int i=0;i<nq;i++){float *f=model.data()+i*24; int axis=0;for(int j=0;j<3;j++)if(f[j]==f[6+j]&&f[j]==f[12+j]&&f[j]==f[18+j])axis=j;
 // geometry includes both face directions, preserve all native exposed faces.
 buffer.insert(buffer.end(),f,f+24);}
 unsigned id;glGenBuffers(1,&id);glBindBuffer(0x8892,id);glBufferData(0x8892,buffer.size()*4,buffer.data(),0x88e4);glBindBuffer(0x8892,0);model.clear();buffer.clear();
 glViewport(0,0,w,h);glEnable(0xb71);vector<unsigned char> pix(w*h*3);
 for(int k=start;k<start+frames;k++){double t=k/(double)(N-1);double span=size*(1.38+.12*t);double side=.16;double ang=25+30*t,el=24+3*t;if(label=="forest"){span*=1.47;el=20+5*t;}
 glClearColor(.065,.104,.109,1);glClear(0x4100);glMatrixMode(0x1701);glLoadIdentity();double ww=span*w/h;
 glOrtho(-ww*(.5+side),ww*(.5-side),-span*.5,span*.5,-5000,5000);glMatrixMode(0x1700);glLoadIdentity();glRotatef(el,1,0,0);glRotatef(-ang,0,1,0);glTranslatef(0,-height*.43,0);
 // Dark studio floor, with a broad pool of light and contact shadow beneath the specimen.
 for(int i=-35;i<35;i++){glBegin(8);for(int j=-35;j<=35;j++)for(int q=0;q<2;q++){
 float x=(i+q)*size*.10,z=j*size*.10;float ax=std::max(0.f,std::abs(x)-size*.49f),az=std::max(0.f,std::abs(z)-size*.49f);
 float shad=.52+.48*(1-std::exp(-(ax*ax+az*az)/(size*size*.008)));float val=(.12+.11*std::exp(-(x*x+z*z)/(size*size*2)))*shad;
 glColor3f(val*.76,val*.99,val);glVertex3f(x,-1,z);}glEnd();}
 glBindBuffer(0x8892,id);glEnableClientState(0x8074);glEnableClientState(0x8076);glVertexPointer(3,0x1406,24,nullptr);glColorPointer(3,0x1406,24,(void*)12);glDrawArrays(7,0,nq*4);glDisableClientState(0x8074);glDisableClientState(0x8076);glBindBuffer(0x8892,0);
 glReadPixels(0,0,w,h,0x1907,0x1401,pix.data());if(fwrite(pix.data(),1,pix.size(),stdout)!=pix.size())return 4;}}
