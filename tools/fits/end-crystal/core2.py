# The core alone, from random starts, with the outer cube and inner glass as measured.
import sys,os; sys.path.insert(0,'.')
exec(open('inner.py').read().split('if __name__')[0])
def fit(args):
    i,sc,starts=args
    f=Frame(i); rng=np.random.default_rng(9000+i)
    lay2=f.layers(f.R@T@Ry(3.0*AGES[i]),0.4375,(0,0))
    v,q=search(f,lambda q:f.outer+lay2+f.layers(qmat(q),sc,(64,0)),rng,starts,keep=30)
    return i,sc,float(v),q.tolist()
if __name__=='__main__':
    with Pool(4) as pool:
        res={}
        for r in pool.imap_unordered(fit,[(i,s,2500) for i in (31,40,55,57) for s in (0.30,0.33,0.36,0.383,0.41)]):
            res.setdefault(r[1],[]).append(r[2])
            if len(res[r[1]])==4: print('size',r[1],round(float(np.mean(res[r[1]])),3),flush=True)
        sc=min(res,key=lambda k:np.mean(res[k]))
        print('best',sc,flush=True)
        out=[]
        for r in pool.imap(fit,[(i,sc,6000) for i in (0,2,4,13,15,16,17,19,24,25,31,34,40,42,44,55,57)]):
            out.append(r); print(r[0],round(r[2],3),flush=True); json.dump({'sc':sc,'fits':out},open('core.json','w'))
