import pathlib,sys
def leb(b,p):
 v=s=0
 while True:
  x=b[p];p+=1;v|=(x&127)<<s;s+=7
  if not x&128:return v,p

def sections(b):
 p=8
 while p<len(b):
  a=p;kind=b[p];p+=1;n,p=leb(b,p);end=p+n;yield kind,b[a:end],b[p:end];p=end
orig=pathlib.Path(sys.argv[1]).read_bytes();special=pathlib.Path(sys.argv[2]).read_bytes()
data=next(sec for kind,sec,payload in sections(orig) if kind==11)
b=special[:8]+b''.join(data if kind==11 else sec for kind,sec,payload in sections(special))
for kind,sec,payload in sections(orig):
 if kind==0 and '--data-only' not in sys.argv[3:]:
  n,p=leb(payload,0);name=payload[p:p+n]
  if name!=b'name':b+=sec
pathlib.Path(sys.argv[2]).write_bytes(b)
