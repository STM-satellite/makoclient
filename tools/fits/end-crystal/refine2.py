# Side count again, harder: many starts, three frames at once, the scroll rate free too.
import sys; sys.path.insert(0,'.')
exec(open('beamfit.py').read().split("if __name__")[0])
FR=(0,4,7)
def one(p,i,n):
    r0,r1,dy0,dy1,phi,uoff,L,v0,rate=p
    U,S,got,missed=hits((r0,r1,dy0,dy1),ages[i],n,phi,step=1) if False else hits_f((r0,r1,dy0,dy1),i,n,phi)
    ok=~np.isnan(U); u=np.where(ok,U,0); s=np.where(ok,S,0)
    ui=np.floor(u*16+uoff).astype(int)%16; vi=np.floor(v0-rate*(ages[i]-ages[0])-s/L*256).astype(int)%256
    M=(tex[vi,ui]&ok).any(1)
    return (M&got).sum()/max((M|got).sum()+missed,1)
def hits_f(p,i,n,phi):
    global dark_cache
    dark_cache={1:DARK[i]}
    return hits(p,ages[i],n,phi,step=1)
def score(p,n): return float(np.mean([one(p,i,n) for i in FR]))
STEP=np.array([0.03,0.02,0.05,0.08,0.06,0.5,0.5,3.0,0.15])
def climb(p,n):
    best=score(p,n); scale=1.0
    while scale>0.04:
        moved=False
        for k in range(9):
            for g in (1,-1):
                for jump in ((1.0,) if k not in (5,7) else (1.0,2.3)):
                    q=p.copy(); q[k]+=g*STEP[k]*max(scale,0.25 if k in (5,7) else 0)*jump; w=score(q,n)
                    if w>best: p,best,moved=q,w,True; break
                if moved: break
        if not moved: scale*=0.6
    return best,p
def fit(n):
    rng=np.random.default_rng(100+n)
    base=np.array([0.73,0.17,0.01,2.49,0.0,8.0,32.0,144.6,2.56])
    tries=[]
    for k in range(160):
        p=base+STEP*rng.normal(size=9)
        p[4]=rng.uniform(0,2*math.pi/n); p[5]=rng.uniform(0,16); p[7]=144.5+rng.normal()*2
        tries.append(p)
    tries.sort(key=lambda p:-score(p,n))
    best=(0,base)
    for p in tries[:5]+[base]:
        v,p=climb(p,n)
        if v>best[0]: best=(v,p)
    return n,best[0],best[1].tolist()
def initf():
    global DARK
    DARK={i:dark(i).ravel() for i in range(len(ages))}
if __name__=='__main__':
    with Pool(4,initializer=initf) as pool:
        res=[]
        for r in pool.imap_unordered(fit,[8,12,16,6,10,24,32,14]):
            res.append(r); print('sides',r[0],'iou %.4f'%r[1],np.round(r[2],3).tolist(),flush=True)
    initf()
    n,v,p=max(res,key=lambda r:r[1]); p=np.array(p); print('BEST',n,v,flush=True)
    for i in range(len(ages)): print('frame',i,'age',ages[i],'iou %.4f'%one(p,i,n),flush=True)
