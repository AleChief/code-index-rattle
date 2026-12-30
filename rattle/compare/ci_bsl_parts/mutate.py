#!/usr/bin/env python3
"""mutate.py ОТКУДА КУДА ЗЕРНО ДОЛЯ_ОБЪЕКТОВ ДОЛЯ_ПОРЧИ — копия выгрузки с испорченными файлами."""
import os, random, re, sys, unicodedata
src,dst,seed,keep,rate=sys.argv[1],sys.argv[2],int(sys.argv[3]),float(sys.argv[4]),float(sys.argv[5])
R=random.Random(seed)
EXT=('.xml','.mdo','.form','.dcs','.rights')
TAG=re.compile(r'<[^<>]*>')
def text_mut(t):
    k=R.randrange(17); n=len(t)
    if n<20: return t
    tags=list(TAG.finditer(t)); m=R.choice(tags) if tags else None
    p=R.randrange(n)
    if k==0: return t[:p]
    if k==1 and m: return t[:m.start()]+t[m.end():]
    if k==2: return t[:p]+R.choice(['&','<','>','&foo;','&#1077;','&#x41;','&amp;','&lt;','"',"'",'\0','<!--','-->',']]>','<![CDATA['])+t[p:]
    if k==3 and m: return t[:m.end()]+'<![CDATA['+R.choice(['Текст','  x  ','a<b'])+']]>'+t[m.end():]
    if k==4 and m: return t[:m.end()]+'<!-- к -->'+t[m.end():]
    if k==5 and m and not m.group().startswith('</'): return t[:m.start()+1]+'a:'+t[m.start()+1:]
    if k==6 and m:
        q=R.choice(tags).group(); return t[:m.start()]+q+t[m.end():]
    if k==7 and m: return t[:m.end()]+R.choice(['\n  ',' \t','  ','\r\n'])+t[m.end():]
    if k==8:
        a=re.search(r'\s(\w+)="([^"]*)"',t[p:]) 
        if a: q=p+a.end(); return t[:q]+f' {a.group(1)}="другое"'+t[q:]
    if k==9:
        a=re.search(r'\sname="([^"]*)"',t[p:])
        if a: s,e=p+a.start(1),p+a.end(1); return t[:s]+R.choice(['','&amp;x','&bad;','а б','&#10;'])+t[e:]
    if k==10 and m: return t[:m.start()]+t[m.start():m.end()]*2+t[m.end():]
    if k==11:
        a=re.search(r'>([^<>\s][^<>]*)<',t[p:])
        if a: s,e=p+a.start(1),p+a.end(1); return t[:s]+R.choice(['','   ','true','false','1','0','Тип.Имя','Одно','  Документ.Ы ','cfg:CatalogRef.Я','cfg:AnyRef','cfg:.X','xs:string','.','..','a.b.c.d','é','е\u0308'])+t[e:]
    if k==12: return ''
    if k==13: return t[p:]
    if k==14: return t+R.choice(['</x>','<x/>','<x>','текст','<!-- '])
    if k==15 and m:
        e=t.find('>',m.end()); q=t[m.start():e+1]; return t[:m.start()]+q+t[m.start():]
    if k==16 and m and m.group().endswith('>') and not m.group().endswith('/>') and not m.group().startswith('</'): return t[:m.end()-1]+'/>'+t[m.end():]
    return t
def mut(b):
    if R.random()>rate: return b
    k=R.randrange(20)
    if k==0: return b'\xff\xfe'+b.decode('utf-8-sig','ignore').encode('utf-16-le')
    if k==1: return b'\xfe\xff'+b.decode('utf-8-sig','ignore').encode('utf-16-be')
    if k==2: i=R.randrange(len(b)+1); return b[:i]+b'\xff\xc0'+b[i:]
    if k==3: return b.decode('utf-8-sig','ignore').encode('cp1251','ignore')
    if k==4: return b[3:] if b[:3]==b'\xef\xbb\xbf' else b'\xef\xbb\xbf'+b
    t=b.decode('utf-8','ignore')
    for _ in range(R.choice([1,1,1,2,4])): t=text_mut(t)
    return t.encode('utf-8','surrogatepass')
def nfd(n): return unicodedata.normalize('NFD',n) if R.random()<rate/4 else n
def copy(s,d,depth):
    os.makedirs(d)
    out=[]
    for e in sorted(os.scandir(s),key=lambda e:e.name):
        if e.name in('.git','.code-index') or e.is_symlink(): continue
        out.append((e,nfd(e.name)))
    for e,name in sorted(out,key=lambda x:os.fsencode(x[1]),reverse=True):
        if e.is_dir():
            if e.name in KINDS_PARENT.get(s,()) and R.random()>keep: continue
            copy(e.path,os.path.join(d,name),depth+1)
        elif e.name.endswith(EXT) or e.name.startswith('Template.'):
            b=open(e.path,'rb').read()
            if len(b)>3_000_000: continue
            if e.name not in('Configuration.xml','Configuration.mdo'): b=mut(b)
            open(os.path.join(d,name),'wb').write(b)
# Объекты прорежаются: папки внутри <Вид>/ у корня выгрузки.
KINDS_PARENT={}
for r,ds,fs in os.walk(src):
    if 'Configuration.xml' in fs or ('Configuration' in ds and os.path.exists(r+'/Configuration/Configuration.mdo')):
        for k in ds:
            if k in('Roles','Subsystems','EventSubscriptions','DefinedTypes','FunctionalOptions','ExchangePlans','CommonTemplates','Configuration'): continue
            KINDS_PARENT[os.path.join(r,k)]=set(os.listdir(os.path.join(r,k)))
copy(src,dst,0)
