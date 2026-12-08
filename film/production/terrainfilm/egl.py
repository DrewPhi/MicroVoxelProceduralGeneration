import ctypes as C, ctypes.util, os
os.environ['EGL_PLATFORM']='surfaceless'
os.environ.setdefault('LP_NUM_THREADS','2')
E=C.CDLL('libEGL.so.1')
P=C.c_void_p; I=C.c_int; U=C.c_uint; F=C.c_float
def ef(n,r,*a):
 f=getattr(E,n);f.restype=r;f.argtypes=a;return f
def ints(*args):return (I*len(args))(*args)
def setup(w,h):
 get=ef('eglGetDisplay',P,P); d=get(None)
 assert ef('eglInitialize',U,P,P,P)(d,None,None)
 config=P(); n=I()
 assert ef('eglChooseConfig',U,P,P,P,I,P)(d,ints(0x3033,1,0x3040,8,0x3024,8,0x3023,8,0x3022,8,0x3025,24,0x3038),C.byref(config),1,C.byref(n)) and n.value
 assert ef('eglBindAPI',U,U)(0x30a2)
 surf=ef('eglCreatePbufferSurface',P,P,P,P)(d,config,ints(0x3057,w,0x3056,h,0x3038))
 ctx=ef('eglCreateContext',P,P,P,P,P)(d,config,None,ints(0x3098,3,0x30fb,3,0x3038))
 assert surf and ctx and ef('eglMakeCurrent',U,P,P,P,P)(d,surf,surf,ctx)
def gl(n,r,*a):
 ptr=ef('eglGetProcAddress',P,C.c_char_p)(('gl'+n).encode());return C.CFUNCTYPE(r,*a)(ptr)
def name(fn):
 x=U();fn(1,C.byref(x));return x.value
def shader(vs,fs):
 make=gl('CreateShader',U,U); source=gl('ShaderSource',None,U,I,P,P);comp=gl('CompileShader',None,U)
 attach=gl('AttachShader',None,U,U); pr=gl('CreateProgram',U)()
 for typ,s in [(35633,vs),(35632,fs)]:
  sh=make(typ);p=C.c_char_p(s.encode());source(sh,1,C.byref(p),None);comp(sh)
  ok=I();gl('GetShaderiv',None,U,U,P)(sh,35713,C.byref(ok))
  if not ok.value:
   log=C.create_string_buffer(10000);gl('GetShaderInfoLog',None,U,I,P,P)(sh,len(log),None,log);raise Exception(log.value)
  attach(pr,sh)
 gl('LinkProgram',None,U)(pr);gl('UseProgram',None,U)(pr);return pr
if __name__=='__main__':
 setup(100,100);print(gl('GetString',C.c_char_p,U)(0x1f01))
