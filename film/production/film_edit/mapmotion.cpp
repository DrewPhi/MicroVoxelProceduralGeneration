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

int main(int ac,char**av){int N=atoi(av[1]),w=1920,h=1080;
 setenv("EGL_PLATFORM","surfaceless",1); setenv("LP_NUM_THREADS","2",0);
 auto d=eglGetDisplay(nullptr);if(!eglInitialize(d,nullptr,nullptr)){fprintf(stderr,"EGL init %x\n",eglGetError());return 2;}eglBindAPI(0x30A2);
 int attrs[]={0x3033,1,0x3040,8,0x3024,8,0x3023,8,0x3022,8,0x3025,24,0x3038};
 void* cfg;int count;eglChooseConfig(d,attrs,&cfg,1,&count);int surf[]={0x3057,w,0x3056,h,0x3038};auto s=eglCreatePbufferSurface(d,cfg,surf);int no[]={0x3038};auto c=eglCreateContext(d,cfg,nullptr,no);
 if(!eglMakeCurrent(d,s,s,c)){fprintf(stderr,"GL init %x\n",eglGetError());return 3;}fprintf(stderr,"GL %s\n",glGetString(0x1F01));

 vector<unsigned char> inp=load<unsigned char>("map.ppm");std::vector<unsigned char> pix(w*h*3);
 glViewport(0,0,w,h);glEnable(0xde1);glBindTexture(0xde1,1);glTexParameteri(0xde1,0x2801,0x2601);glTexParameteri(0xde1,0x2800,0x2601);
 glTexImage2D(0xde1,0,0x1907,3000,1700,0,0x1907,0x1401,inp.data()+inp.size()-3000*1700*3);glColor3f(1,1,1);
 for(int k=0;k<N;k++){float t=k/(float)N,d=.32+t*.045f,x=.40f+t*.08f,y=.45f+t*.05f;
 glBegin(7);for(int i=0;i<4;i++){float a=i==0||i==3?-1.f:1.f,b=i<2?-1.f:1.f;glTexCoord2f(x+d*a,y+d*b);glVertex3f(a,b,0);}glEnd();
 glReadPixels(0,0,w,h,0x1907,0x1401,pix.data());if(fwrite(pix.data(),1,pix.size(),stdout)!=pix.size())return 4;
 }}
