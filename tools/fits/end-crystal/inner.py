# Inner glass and core orientations per frame, from random starts; the outer cube as measured.
import sys,os; sys.path.insert(0,'.')
from common import *
from multiprocessing import Pool
tex=np.asarray(Image.open('end_crystal.png').convert('RGBA'),float)
FILES=sorted(glob.glob('spin/*.png'))
AGES=[22+2*i for i in range(60)]
PITCH=-20
def Ry(a):
    a=math.radians(a); return np.array([[math.cos(a),0,math.sin(a)],[0,1,0],[-math.sin(a),0,math.cos(a)]])
T=rotvec(np.array([1,0,1])/math.sqrt(2)*math.radians(60))
def height(a): return 0.95+0.4*math.sin(0.2*a)-0.05*math.cos(0.4*a)
def sample(p,ax,sign,uvo):
    x,y,z=p[:,0],p[:,1],p[:,2]; u,v=uvo
    if ax==0: a,b,uo,vo=z*sign,-y,(u+32 if sign>0 else u),v+16
    elif ax==2: a,b,uo,vo=-x*sign,-y,(u+48 if sign>0 else u+16),v+16
    else: a,b,uo,vo=x,z*sign,(u+32 if sign>0 else u+16),v
    tx=np.clip(((a+1)*8).astype(int),0,15)+uo; ty=np.clip(((b+1)*8).astype(int),0,15)+vo
    return tex[ty,tx]
def basis_n(n):
    x,y,z=n; return np.array([1,x,y,z,x*y,y*z,x*z,x*x-y*y,3*z*z-1])
LIGHT=np.load('light.npy') if os.path.exists('light.npy') else None
def shade(n): return 1.0 if LIGHT is None else float(np.clip(basis_n(n)@LIGHT,0.15,1.0))
def magenta(i): return (i[...,0]>i[...,1]*1.25)&(i[...,2]>i[...,1]*1.25)
class Frame:
    def __init__(s,i,step=2):
        img=np.asarray(Image.open(FILES[i]).convert('RGB'),float)
        s.centre=np.array([0.5,5.0+height(AGES[i]),4.0]); s.R=Ry(3.0*AGES[i])@T
        cx,cy=project(s.centre[None],PITCH)[0]
        xs=np.arange(int(cx)-70,int(cx)+71,step); ys=np.arange(int(cy)-70,min(int(cy)+71,397),step)
        uu,vv=np.meshgrid(xs,ys); s.px=uu.ravel(); s.py=vv.ravel()
        s.dirs=rays(s.px.astype(float),s.py.astype(float),PITCH)
        # sky: a smooth surface through the pixels well outside the crystal
        gy,gx=np.mgrid[int(cy)-130:min(int(cy)+131,397):4, int(cx)-130:int(cx)+131:4]
        far=np.hypot(gx-cx,gy-cy)>95
        basis=lambda x,y:np.stack([((x-cx)/130)**i*((y-cy)/130)**j for i in range(6) for j in range(6-i)],-1)
        coef=np.linalg.lstsq(basis(gx[far],gy[far]),img[gy[far],gx[far]],rcond=None)[0]
        s.bg=basis(s.px,s.py)@coef; s.got=img[s.py,s.px]; s.N=len(s.px)
        s.cross=(np.abs(s.px-427)<9)&(np.abs(s.py-240)<9)
        s.outer=s.layers(s.R,0.5,(0,0))
    def layers(s,M,half,uvo):
        o=M.T@(EYE-s.centre)/half; d=s.dirs@M/half; out=[]
        for ax in range(3):
            for sign in (1,-1):
                with np.errstate(divide='ignore',invalid='ignore'):
                    k=(sign-o[ax])/d[:,ax]; p=o+d*k[:,None]
                    ok=(k>0)&(np.abs(p[:,(ax+1)%3])<=1)&(np.abs(p[:,(ax+2)%3])<=1)
                idx=np.nonzero(ok)[0]
                if not len(idx): continue
                c=sample(p[idx],ax,sign,uvo); keep=c[:,3]>10
                n=M[:,ax]*sign; c=c.copy(); c[:,:3]*=shade(n)
                depth=np.full(s.N,np.inf); rgba=np.zeros((s.N,4))
                depth[idx[keep]]=k[idx[keep]]; rgba[idx[keep]]=c[keep]
                out.append((depth,rgba))
        return out
    def paint(s,layers):
        D=np.stack([l[0] for l in layers]); C=np.stack([l[1] for l in layers])
        order=np.argsort(-D,axis=0); n=np.arange(s.N); out=s.bg.copy()
        for r in range(len(D)):
            sel=order[r]; m=np.isfinite(D[sel,n]); c=C[sel[m],n[m]]; al=c[:,3:4]/255
            out[m]=c[:,:3]*al+out[m]*(1-al)
        return out
    def score(s,layers):
        r=s.paint(layers)
        e=np.minimum(np.abs(r-s.got).mean(1),60)+60*(magenta(r)!=magenta(s.got))
        e[s.cross]=0
        return e.mean()
def quat(rng):
    q=rng.normal(size=4); return q/np.linalg.norm(q)
def search(f,build,rng,starts,keep=12):
    c=sorted(((f.score(build(q)),n,q) for n,q in enumerate(quat(rng) for _ in range(starts))))[:keep]
    best=(1e9,None)
    for v,_,q in c:
        step=0.15
        while step>0.004:
            moved=False
            for i in range(4):
                for sg in (1,-1):
                    t=q.copy(); t[i]+=sg*step; t/=np.linalg.norm(t); w=f.score(build(t))
                    if w<v: v,q,moved=w,t,True; break
            if not moved: step*=0.6
        if v<best[0]: best=(v,q)
    return best
def fit(args):
    i,si,sc,starts=args
    f=Frame(i); rng=np.random.default_rng(7000+i)
    # the core first, seen through the measured outer cube alone, then the inner glass, then both again
    v,q3=search(f,lambda q:f.outer+f.layers(qmat(q),sc,(64,0)),rng,starts)
    v,q2=search(f,lambda q:f.outer+f.layers(qmat(q),si,(0,0))+f.layers(qmat(q3),sc,(64,0)),rng,starts)
    lay2=f.layers(qmat(q2),si,(0,0))
    v,q3=search(f,lambda q:f.outer+lay2+f.layers(qmat(q),sc,(64,0)),rng,starts)
    lay3=f.layers(qmat(q3),sc,(64,0))
    v,q2=search(f,lambda q:f.outer+f.layers(qmat(q),si,(0,0))+lay3,rng,starts)
    return i,si,sc,float(v),q2.tolist(),q3.tolist()
if __name__=='__main__':
    with Pool(4) as pool:
        # sizes first, on three frames
        res={}
        jobs=[(i,si,sc,1200) for i in (15,24,40) for si in (0.40,0.42,0.44,0.46) for sc in (0.28,0.32,0.36,0.39)]
        for r in pool.imap_unordered(fit,jobs):
            res.setdefault((r[1],r[2]),[]).append(r[3])
            if len(res[(r[1],r[2])])==3: print('size',r[1],r[2],round(float(np.mean(res[(r[1],r[2])])),3),flush=True)
        si,sc=min((k for k in res),key=lambda k:np.mean(res[k]))
        print('best size',si,sc,flush=True)
        out=[]
        for r in pool.imap(fit,[(i,si,sc,2500) for i in (0,2,4,13,15,16,17,19,24,25,31,34,40,42,44,55,57)]):
            out.append(r); print(r[0],round(r[3],3),flush=True); json.dump({'si':si,'sc':sc,'fits':out},open('inner.json','w'))
