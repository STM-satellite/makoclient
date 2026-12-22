# Outer cube orientation, height and size from silhouettes alone, from random starts.
import sys; sys.path.insert(0,'.')
from common import *
from multiprocessing import Pool
PITCH=-20; Z=4.0
FILES=sorted(glob.glob('spin/*.png'))
VALID=np.ones((420,454),bool); VALID[397:,:]=False; VALID[232:249,219:236]=False; VALID[360:,385:]=False
def mask_of(f):
    a=np.asarray(Image.open(f).convert('RGB'),float)
    # the vignette scales all channels alike, so compare each row's colour ratios
    c=a[:,:,:2]/np.maximum(a[:,:,2:3],1)
    bg=np.median(np.concatenate([c[:,200:240],c[:,615:654]],1),1)[:,None,:]
    m=(np.abs(c-bg).max(2)>0.035)[:420,200:654]
    return m&VALID
def hull(pts):
    pts=sorted(map(tuple,pts))
    def cr(o,a,b): return (a[0]-o[0])*(b[1]-o[1])-(a[1]-o[1])*(b[0]-o[0])
    lo=[];up=[]
    for p in pts:
        while len(lo)>1 and cr(lo[-2],lo[-1],p)<=0: lo.pop()
        lo.append(p)
    for p in reversed(pts):
        while len(up)>1 and cr(up[-2],up[-1],p)<=0: up.pop()
        up.append(p)
    return lo[:-1]+up[:-1]
def fill(poly):
    im=Image.new('1',(454,420)); ImageDraw.Draw(im).polygon([(x-200,y) for x,y in poly],fill=1); return np.asarray(im,bool)&VALID
def shape(M):
    ys,xs=np.nonzero(M); return M, (xs.min()+xs.max())/2+200, (ys.min()+ys.max())/2
def height_from_row(row):
    f,r,u=camera(PITCH); d=f+u*((240-row-.5)/F); k=(Z-EYE[2])/d[2]; return (EYE+d*k)[1]
def score(p,half,M):
    q=p[:4]; h=p[4]
    P=(CORNERS*half)@qmat(q).T+np.array([0.5,h,Z])
    m=fill(hull(project(P,PITCH)))
    return (m&M).sum()/max((m|M).sum(),1)
def refine(p,half,M,iters=60):
    best=score(p,half,M); step=np.array([0.12,0.12,0.12,0.12,0.04])
    for _ in range(iters):
        moved=False
        for i in range(5):
            for s in (1,-1):
                q=p.copy(); q[i]+=s*step[i]; q[:4]/=np.linalg.norm(q[:4]); v=score(q,half,M)
                if v>best: p,best,moved=q,v,True; break
        if not moved:
            step*=0.6
            if step[0]<0.003: break
    return best,p
def fit(args):
    i,half=args
    M=mask_of(FILES[i]); M,cx,cy=shape(M)
    rng=np.random.default_rng(1000+i)
    h0=height_from_row(cy)
    starts=[]
    for _ in range(2500):
        q=rng.normal(size=4); q/=np.linalg.norm(q); p=np.append(q,h0)
        starts.append((score(p,half,M),p))
    starts.sort(key=lambda s:-s[0])
    found=[]
    for _,p in starts[:40]:
        v,p=refine(p,half,M); found.append((v,p))
    found.sort(key=lambda s:-s[0])
    keep=[]
    for v,p in found:
        R=qmat(p[:4])
        if v<found[0][0]-0.02: break
        if all(min(angle_of(R.T@qmat(k[1][:4])@S) for S in SYM)>6 for k in keep): keep.append((v,p))
    return i,half,[(float(v),p.tolist()) for v,p in keep[:6]]
if __name__=='__main__':
    with Pool(3) as pool:
        # the size first, on a few frames
        sizes={h:np.mean([r[2][0][0] for r in pool.map(fit,[(i,h) for i in (0,7,15,23,31,39)])]) for h in (0.46,0.48,0.49,0.50,0.51,0.52,0.54)}
        print('size',{k:round(float(v),4) for k,v in sizes.items()},flush=True)
        half=max(sizes,key=sizes.get)
        res={}
        for i,h,keep in pool.imap(fit,[(i,half) for i in range(len(FILES))]):
            res[i]=keep
            print(i,FILES[i],len(keep),[round(k[0],3) for k in keep],'h',round(keep[0][1][4],3),flush=True)
            json.dump({'half':half,'frames':res,'files':FILES},open('outer.json','w'))
