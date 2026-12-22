# The face light, fitted from the outer cube's frame texels that are nearest to the eye.
import sys; sys.path.insert(0,'.')
exec(open('inner.py').read().split('if __name__')[0])
A=[];b=[]
for i in range(0,60):
    f=Frame(i,2)
    best=np.full(f.N,np.inf); tl=np.zeros(f.N); nn=np.zeros((f.N,3)); al=np.zeros(f.N)
    o=f.R.T@(EYE-f.centre)/0.5; d=f.dirs@f.R/0.5
    for ax in range(3):
        for sign in (1,-1):
            with np.errstate(divide='ignore',invalid='ignore'):
                k=(sign-o[ax])/d[:,ax]; p=o+d*k[:,None]
                ok=(k>0)&(np.abs(p[:,(ax+1)%3])<=0.99)&(np.abs(p[:,(ax+2)%3])<=0.99)
            idx=np.nonzero(ok)[0]
            if not len(idx): continue
            c=sample(p[idx],ax,sign,(0,0)); sel=(c[:,3]>250)&(k[idx]<best[idx]); j=idx[sel]
            best[j]=k[j]; tl[j]=c[sel,:3].mean(1); nn[j]=f.R[:,ax]*sign
    m=np.isfinite(best)&(tl>40)&(~f.cross)
    for j in np.nonzero(m)[0][::4]:
        A.append(basis_n(nn[j])); b.append(f.got[j].mean()/tl[j])
A=np.array(A);b=np.array(b); w=np.ones(len(b))
for it in range(8):
    x=np.linalg.lstsq(A*w[:,None],b*w,rcond=None)[0]; r=np.abs(A@x-b); w=1/np.maximum(r,0.02)**0.5
print(len(b),np.round(x,4),'median abs res',np.median(np.abs(A@x-b)))
np.save('light.npy',x)
