import sys,numpy as np
from PIL import Image
def blobs(path,sel):
    F=np.array(Image.open(path).convert('RGB'),int)
    R,G,B=F[...,0],F[...,1],F[...,2]
    m=sel(R,G,B); m[110:200,300:560]=False
    lab=np.zeros(m.shape,int); out=[]
    H,W=m.shape
    for y,x in zip(*np.nonzero(m)):
        if lab[y,x]: continue
        st=[(y,x)]; lab[y,x]=1; pts=[]
        while st:
            cy,cx=st.pop(); pts.append((cy,cx))
            for ny,nx in ((cy+1,cx),(cy-1,cx),(cy,cx+1),(cy,cx-1)):
                if 0<=ny<H and 0<=nx<W and m[ny,nx] and not lab[ny,nx]: lab[ny,nx]=1; st.append((ny,nx))
        p=np.array(pts); c=F[p[:,0],p[:,1]].mean(0)
        out.append((len(p),np.ptp(p[:,1])+1,np.ptp(p[:,0])+1,p[:,1].mean()+0.5,p[:,0].mean()+0.5,c))
    return out
