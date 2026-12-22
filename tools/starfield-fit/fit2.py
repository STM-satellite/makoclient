import io,zipfile,numpy as np
from blob import *
T=np.array(Image.open(io.BytesIO(zipfile.ZipFile(sys.argv[2]).read('assets/minecraft/textures/entity/end_portal.png'))).convert('L'),float)
M=(T>T.max()*0.6).astype(float)
# allow a texel of slack
M=np.maximum.reduce([np.roll(M,(a,b),(0,1)) for a in (-1,0,1) for b in (-1,0,1)])
FM=np.conj(np.fft.rfft2(M))
def fit(P,sx,sy,flipx,flipy):
    iu=np.floor(P[:,0]*flipx/sx).astype(int)&255; iv=np.floor(P[:,1]*flipy/sy).astype(int)&255
    H=np.zeros((256,256)); np.add.at(H,(iv,iu),1)
    r=np.fft.irfft2(np.fft.rfft2(H)*FM,s=M.shape); i=np.argmax(r); return r.ravel()[i]/len(P), divmod(int(i),256)
b=blobs(sys.argv[1],lambda R,G,B:(G>70)&(G>R+20))
for shape in ((5,3),(4,2)):
    P=np.array([(x,y) for n,w,h,x,y,c in b if (w,h)==shape])
    print(shape,len(P),'texel fill',M.mean())
    best=[]
    for sy in np.arange(1.2,7.0,0.002):
        for aniso in (854/480,1.0,480/854):
            for fx,fy in ((1,1),(-1,-1),(1,-1),(-1,1)):
                for swap in (False,True):
                    Q=P[:,::-1] if swap else P
                    s,t=fit(Q,sy*aniso,sy,fx,fy); best.append((s,sy,aniso,fx,fy,swap,t))
    best.sort(key=lambda t:-t[0])
    for r in best[:5]: print(round(float(r[0]),3),round(float(r[1]),3),round(r[2],3),r[3:])
