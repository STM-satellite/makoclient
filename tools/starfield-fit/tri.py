import io,sys,zipfile,collections,itertools,numpy as np
from blob import *
T=np.array(Image.open(io.BytesIO(zipfile.ZipFile(sys.argv[2]).read('assets/minecraft/textures/entity/end_portal.png'))).convert('L'),float)
heads=[]
for y in range(256):
    for x in range(256):
        v=T[y,x]
        if v>T.max()*0.6 and v==T[np.ix_([(y+d)%256 for d in (-1,0,1)],[(x+d)%256 for d in (-1,0,1)])].max(): heads.append((x+0.5,y+0.5))
H=np.array(heads)
FULL=np.vstack([H+(dx,dy) for dx in (-256,0,256) for dy in (-256,0,256)])
def triangles(P,centres,K):
    out=[]
    seen=set()
    for i in centres:
        d=((P-P[i])**2).sum(1); near=np.argsort(d)[1:K+1]
        for j,k in itertools.combinations(near,2):
            key=tuple(sorted((i,j,k)))
            if key in seen: continue
            seen.add(key)
            v=P[list(key)]
            s=[np.linalg.norm(v[1]-v[2]),np.linalg.norm(v[0]-v[2]),np.linalg.norm(v[0]-v[1])]
            o=np.argsort(s); a,b,c=v[o]; la,lb,lc=np.sort(s)
            if la<0.2*lc or lb>0.96*lc: continue
            cross=(b-a)[0]*(c-a)[1]-(b-a)[1]*(c-a)[0]
            out.append((la/lc,lb/lc,np.sign(cross),lc,a,b,c))
    return out
tex=triangles(FULL,[i for i in range(len(FULL)) if 0<=FULL[i,0]<256 and 0<=FULL[i,1]<256],14)
grid=collections.defaultdict(list)
for t in tex: grid[(int(t[0]/0.04),int(t[1]/0.04),t[2])].append(t)
b=blobs(sys.argv[1],lambda R,G,B:(G>60)&(G>R+18))
b=[t for t in b if t[0]>=6]
P=np.array([(x/854*256,y/480*256) for n,w,h,x,y,c in b]); C=np.array([c for *_,c in b])
chroma=C/C.sum(1,keepdims=True)
print(len(heads),'heads',len(P),'blobs',len(tex),'tex triangles')
# neighbours of the same tint belong to the same layer
votes=collections.Counter()
for i in range(len(P)):
    d=((P-P[i])**2).sum(1)+((chroma-chroma[i])**2).sum(1)*1e6*0+np.where(np.abs(chroma-chroma[i]).max(1)>0.025,1e9,0)
    near=np.argsort(d)[:8]
    for t in triangles(P[near],[list(near).index(i)] if i in near else [0],7):
        for da in (-1,0,1):
          for db in (-1,0,1):
            for refl in (1,-1):
              for u in grid.get((int(t[0]/0.04)+da,int(t[1]/0.04)+db,t[2]*refl),()):
                if abs(u[0]-t[0])>0.02 or abs(u[1]-t[1])>0.02: continue
                k=u[3]/t[3]
                if not 0.2<k<6: continue
                pa,pb,pc=(np.array([q[0],q[1]*refl]) for q in t[4:])
                z=(pc-pa); w=u[6]-u[4]
                th=(np.arctan2(w[1],w[0])-np.arctan2(z[1],z[0]))%(2*np.pi)
                R=k*np.array([[np.cos(th),-np.sin(th)],[np.sin(th),np.cos(th)]])
                tr=np.mean([q_u-R@q_f for q_u,q_f in zip(u[4:],(pa,pb,pc))],0)
                err=max(np.linalg.norm(R@q_f+tr-q_u) for q_u,q_f in zip(u[4:],(pa,pb,pc)))
                if err>1.2: continue
                votes[(refl,int(round(np.degrees(th)/2))%180,int(round(np.log(k)/0.03)))]+=1
for key,n in votes.most_common(20):
    print(n,'refl',key[0],'angle',key[1]*2,'k',round(float(np.exp(key[2]*0.03)),3))
