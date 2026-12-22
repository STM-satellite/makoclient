# The beam: its shape from the outline, then sides, texture length, turn and scroll from the holes.
import sys,glob,math,numpy as np
sys.path.insert(0,'.')
from common import *
from multiprocessing import Pool
tex=np.asarray(Image.open('beam/end_crystal_beam.png').convert('RGBA'))[...,3]>25
ages=[float(a) for a in open('beam/ages.txt').read().split()]
PITCH=-25
def centre(a): return np.array([12.5,8+0.95+0.4*math.sin(0.2*a)-0.05*math.cos(0.4*a),14.5])
X0,X1,Y0,Y1=170,380,225,345
def dark(i):
    a=np.asarray(Image.open('beam/%02d.png'%i).convert('RGB'),float)[Y0:Y1,X0:X1]
    return a.mean(2)<105
def ring(c,axis,r,n=64,phi=0.0):
    up=np.array([0,1.0,0])-axis*axis[1]; up/=np.linalg.norm(up); side=np.cross(axis,up)
    t=phi+np.arange(n)*2*math.pi/n
    return c+r*(np.cos(t)[:,None]*up+np.sin(t)[:,None]*side), up, side
def ends(p,a):
    return centre(a)+np.array([0,p[2],0]), np.array([-12.5,8+p[3],14.5])
def edges(M):
    out=[]
    for x in range(0,X1-X0-10,10):
        ys=np.nonzero(M[:,x:x+10])[0]
        out.append((x,np.percentile(ys,1),np.percentile(ys,99)) if len(ys)>6 else None)
    return out
def outline(p,a,obs):
    c0,c1=ends(p,a); axis=(c1-c0)/np.linalg.norm(c1-c0)
    pts=[]
    for s in np.linspace(0,1,120):
        pts.append(project(ring(c0+(c1-c0)*s,axis,p[0]+(p[1]-p[0])*s)[0],PITCH))
    pts=np.concatenate(pts)-(X0,Y0)
    err=[]
    for o in obs:
        if o is None: continue
        x,t,b=o; m=(pts[:,0]>=x)&(pts[:,0]<x+10)
        if not m.any(): err+= [20,20]; continue
        err+=[abs(pts[m,1].min()+0.5-t),abs(pts[m,1].max()-0.5-b)]
    return np.mean(np.minimum(err,8))
def shape():
    obs=[edges(dark(i)) for i in range(len(ages))]
    cost=lambda p: np.mean([outline(p,ages[i],obs[i]) for i in range(0,len(ages),2)])
    rng=np.random.default_rng(1)
    starts=sorted(((cost(p),n,p) for n,p in enumerate(rng.uniform([0.02,0.02,-1.5,0],[1.2,1.2,0.5,4],(600,4)))))[:6]
    best=(1e9,None)
    for v,_,p in starts:
        step=np.array([0.1,0.1,0.2,0.3])
        while step.max()>0.004:
            moved=False
            for i in range(4):
                for g in (1,-1):
                    q=p.copy(); q[i]+=g*step[i]; w=cost(q)
                    if w<v: v,p,moved=w,q,True; break
            if not moved: step*=0.6
        if v<best[0]: best=(v,p)
    return best
def hits(p,a,n,phi,step=2):
    # for every pixel, where each side of an n sided tube is met: around (0..1) and along (blocks)
    c0,c1=ends(p,a); length=np.linalg.norm(c1-c0); axis=(c1-c0)/length
    xs=np.arange(X0,X1,step); ys=np.arange(Y0,Y1,step); uu,vv=np.meshgrid(xs,ys)
    D=rays(uu.ravel().astype(float),vv.ravel().astype(float),PITCH)
    A,_,_=ring(c0,axis,p[0],n,phi); B,_,_=ring(c1,axis,p[1],n,phi)
    U=[];S=[]
    for f in range(n):
        a0,a1,b0,b1=A[f],A[(f+1)%n],B[f],B[(f+1)%n]
        nrm=np.cross(a1-a0,b0-a0); k=((a0-EYE)@nrm)/(D@nrm); P=EYE+D*k[:,None]
        s=(P-c0)@axis/length
        l=a0+(b0-a0)*s[:,None]; r=a1+(b1-a1)*s[:,None]
        e=r-l; w=((P-l)*e).sum(1)/np.maximum((e*e).sum(1),1e-12)
        ok=(k>0)&(s>=0)&(s<=1)&(w>=0)&(w<1)
        U.append(np.where(ok,(f+w)/n,np.nan)); S.append(np.where(ok,s*length,np.nan))
    U=np.stack(U,1);S=np.stack(S,1)
    # at most two sides are met
    order=np.argsort(np.isnan(U),1,kind='stable')[:,:2]
    U=np.take_along_axis(U,order,1);S=np.take_along_axis(S,order,1)
    got=dark_cache[step]
    keep=~np.isnan(U[:,0])
    return U[keep],S[keep],got[keep],(got&~keep).sum()
def match(U,S,got,missed,L,reps,flip):
    ok=~np.isnan(U); u=np.where(ok,U,0); s=np.where(ok,S,0)
    v=((s/L*256)*flip).astype(int)
    best=(-1,0,0)
    phases=np.arange(256)
    for off in range(16):
        ui=((u*16*reps).astype(int)+off)%16
        M=(tex[(v[:,:,None]+phases[None,None,:])%256,ui[:,:,None]]&ok[:,:,None]).any(1)
        inter=(M&got[:,None]).sum(0); union=(M|got[:,None]).sum(0)+missed
        iou=inter/np.maximum(union,1); k=int(iou.argmax())
        if iou[k]>best[0]: best=(float(iou[k]),off,k)
    return best
def search(args):
    p,n,phi,reps=args
    U,S,got,missed=hits(p,ages[0],n,phi)
    out=[]
    for L in np.arange(8,68,1.0):
        for flip in (1,-1):
            iou,off,k=match(U,S,got,missed,L,reps,flip)
            out.append((iou,n,phi,reps,float(L),flip,off,k))
    return max(out)
def init(step):
    global dark_cache
    d=dark(0); dark_cache={2:d[::2,::2].ravel()}
if __name__=='__main__':
    init(2)
    v,p=shape(); print('shape err %.3f r0 %.3f r1 %.3f dy0 %.3f dy1 %.3f'%(v,*p),flush=True)
    jobs=[(p,n,phi*2*math.pi/n,reps) for n in (3,4,5,6,7,8,9,10,12,16) for phi in (0,0.25,0.5,0.75) for reps in (1,2)]
    best={}
    with Pool(4,initializer=init,initargs=(2,)) as pool:
        for i,r in enumerate(pool.imap_unordered(search,jobs)):
            if r[0]>best.get(r[1],(0,))[0]:
                best[r[1]]=r; print('sides',r[1],'iou %.3f phi %.3f reps %d L %.1f flip %d off %d phase %d'%(r[0],r[2],r[3],r[4],r[5],r[6],r[7]),flush=True)
    for n,r in sorted(best.items(),key=lambda x:-x[1][0])[:4]: print('BEST',n,['%.3f'%x for x in r])
