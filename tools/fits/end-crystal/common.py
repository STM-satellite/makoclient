import numpy as np, glob, math, json, sys
from PIL import Image, ImageDraw
F=240/math.tan(math.radians(35))
def camera(pitch):
    p=math.radians(pitch)
    return (np.array([0,-math.sin(p),math.cos(p)]), np.array([-1.0,0,0]), np.array([0,math.cos(p),math.sin(p)]))
EYE=np.array([0.5,5.62,0.5])
def project(P,pitch):
    f,r,u=camera(pitch); d=P-EYE; z=d@f
    return np.stack([427+F*(d@r)/z, 240-F*(d@u)/z],-1)
def rays(px,py,pitch):
    f,r,u=camera(pitch)
    return f+r*((px+.5-427)/F)[:,None]+u*((240-py-.5)/F)[:,None]
def qmat(q):
    w,x,y,z=q/np.linalg.norm(q)
    return np.array([[1-2*(y*y+z*z),2*(x*y-z*w),2*(x*z+y*w)],[2*(x*y+z*w),1-2*(x*x+z*z),2*(y*z-x*w)],[2*(x*z-y*w),2*(y*z+x*w),1-2*(x*x+y*y)]])
def rotvec(v):
    t=np.linalg.norm(v)
    if t<1e-12: return np.eye(3)
    k=v/t; K=np.array([[0,-k[2],k[1]],[k[2],0,-k[0]],[-k[1],k[0],0]])
    return np.eye(3)+math.sin(t)*K+(1-math.cos(t))*(K@K)
def symmetries():
    out=[]
    import itertools
    for perm in itertools.permutations(range(3)):
        for s in itertools.product((1,-1),repeat=3):
            M=np.zeros((3,3))
            for i in range(3): M[i,perm[i]]=s[i]
            if np.linalg.det(M)>0: out.append(M)
    return out
SYM=symmetries()
def angle_of(R): return math.degrees(math.acos(max(-1,min(1,(np.trace(R)-1)/2))))
CORNERS=np.array([[x,y,z] for x in (-1,1) for y in (-1,1) for z in (-1,1)],float)
