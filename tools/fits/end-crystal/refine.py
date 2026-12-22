# Each side count on its own: every other number free, at full resolution.
import sys; sys.path.insert(0,'.')
exec(open('beamfit.py').read().split("if __name__")[0])
def mask(p,i,n):
    r0,r1,dy0,dy1,phi,uoff,L,v0=p
    U,S,got,missed=hits((r0,r1,dy0,dy1),ages[i],n,phi,step=1)
    ok=~np.isnan(U); u=np.where(ok,U,0); s=np.where(ok,S,0)
    ui=np.floor(u*16+uoff).astype(int)%16; vi=np.floor(v0-s/L*256).astype(int)%256
    M=(tex[vi,ui]&ok).any(1)
    return M,got,missed
def iou(p,i,n):
    M,got,missed=mask(p,i,n)
    return (M&got).sum()/max((M|got).sum()+missed,1)
def climb(p,i,n,step,free=range(8),floor=0.02):
    best=iou(p,i,n); step=step.copy(); scale=1.0
    while scale>floor:
        moved=False
        for k in free:
            for g in (1,-1):
                q=p.copy(); q[k]+=g*step[k]*scale; w=iou(q,i,n)
                if w>best: p,best,moved=q,w,True; break
        if not moved: scale*=0.6
    return best,p
STEP=np.array([0.04,0.02,0.08,0.12,0.08,0.7,0.8,6.0])
def fit(n):
    start=np.array([0.711,0.137,0.018,2.529,0.0,8.0,32.0,144.0])
    rng=np.random.default_rng(n); best=(0,start)
    tries=[start]+[start+STEP*rng.normal(size=8)*2 for _ in range(30)]
    for p in sorted(tries,key=lambda p:-iou(p,0,n))[:6]:
        v,p=climb(p,0,n,STEP)
        if v>best[0]: best=(v,p)
    return n,best[0],best[1].tolist()
if __name__=='__main__':
    dark_cache={1:dark(0).ravel()}
    def initf():
        global dark_cache
        dark_cache={1:dark(0).ravel()}
    with Pool(3,initializer=initf) as pool:
        res=[]
        for r in pool.imap_unordered(fit,[3,4,5,6,7,8,9,10,11,12,14,16,24]):
            res.append(r); print('sides',r[0],'iou %.4f'%r[1],np.round(r[2],3).tolist(),flush=True)
    n,v,p=max(res,key=lambda r:r[1]); p=np.array(p); print('BEST',n,v,flush=True)
    # the same numbers on later frames, only the scroll free
    for i in range(1,len(ages)):
        dark_cache={1:dark(i).ravel()}
        cands=[]
        for v0 in range(0,256,1):
            q=p.copy(); q[7]=v0; cands.append((iou(q,i,n),v0))
        w,v0=max(cands); print('frame',i,'age',ages[i],'iou %.4f'%w,'v0',v0,flush=True)
