"""Вводы хука: все инструменты, случайные команды, неверные типы полей, порча байтов."""
import itertools, json, os, random
from folders import F

ENV={'PATH':os.environ['PATH'],'HOME':str(F/'home'),'CODE_INDEX_GUARD_CONFIG':str(F/'guard.toml')}
A,B,C,N,D,E,L,X,I,U=[str(F/n) for n in ('app','app-guard','Проекты/Мой репо','noindex_repo','stopped','crashed','live','corrupt','app/inner','outside')]

RELS=['Cargo.toml','Cargo.lock','.gitignore','.env','Dockerfile','README.md','readme.md','src/main.rs','src/lib.rs','src/readme.MD','src/a b.rs','src/fresh.rs','src/gone.rs','src/new.rs','src/over.rs','big.html','page.html',
 'base/Documents/ЗаказКлиента/Ext/ObjectModule.bsl','base/Ёлка/файл с пробелом.md','img/logo.png','data/form.svg','data/conf.yaml','target/release/app','target/release/notes.md','node_modules/m/index.js','.venv/Lib/a.py',
 'tests/report_run_2026.json','tests/test_a.py','skipme/x.py',"src/it's.rs",'src/sub/deep/mod.rs','inner/src/in.go','src','base','','target','нет такого.rs','src/../src/main.rs','./src/main.rs','src//main.rs']
ROOTED=[f'{A}/{r}'.rstrip('/') for r in RELS]+[f'{B}/main.py',B,f'{C}/src/Модуль.bsl',f'{C}/опись.md',C,f'{N}/a.py',N,f'{D}/a.py',D,f'{E}/a.py',E,f'{L}/a.py',L,f'{X}/a.py',X,f'{I}/src/in.go',I,
 f'{U}/readme.txt',f'{U}/src/z.py',U,f'{A}-other/x.rs',f'{A}x/src/main.rs','/','/etc/hosts','/nonexistent/x','C:/Users/x/a.rs','C:\\Users\\x\\a.rs','/c/Users/x','~/proj/a.py','','.','..',A.upper()+'/SRC/MAIN.RS',A+'/',A+'//src/main.rs',A.replace('/','\\')+'\\src\\main.rs']
CWDS=[None,A,f'{A}/src',f'{A}/target',B,C,D,L,E,N,X,I,U,'/','',str(F),A+'/',A.replace('/','\\'),f'{A}/base/Ёлка',str(F/'home')]
ARGS=[[],[],[],['--mcp-prefix','mcp__code-index__'],['--mcp-prefix'],['x','--mcp-prefix','пр']]

def inputs(commands, spoiled, seed):
    """Пары (вид, байты stdin) и генератор, которым они получены."""
    cases=[]
    rnd=random.Random(seed)
    def add(tool,inp,cwd=None,extra=None):
        p={'tool_name':tool,'tool_input':inp}
        if cwd is not None: p['cwd']=cwd
        if extra: p.update(extra)
        cases.append((tool,json.dumps(p,ensure_ascii=rnd.random()<.3).encode()))
    # --- Read
    for p in ROOTED+RELS:
        add('Read',{'file_path':p},A)
    for p in rnd.sample(ROOTED,25):
        for lim,off in itertools.product([None,0,1,2,-1,1.0,'1',True],[None,0,1,2,'1']):
            i={'file_path':p}
            if lim is not None: i['limit']=lim
            if off is not None: i['offset']=off
            if rnd.random()<.35: add('Read',i,rnd.choice(CWDS))
    # --- Grep / Glob
    GLOBS=[None,'','*.rs','**/*.rs','.env','*.png','*.PNG','src/**','target/**','**/target/*','report_run_1.json','tests/*_run_*.json','*.tmp','a.tmp','Cargo.lock','src/main.rs','skipme/**','ПропуститьМеня/*','пропуститьменя','*','**','?.rs','*.epf',f'{A}/src/*.rs',f'{A}/target/*',f'{B}/*.py',f'{U}/*.txt','[ab].rs','{a,b}.rs','файл*','src\\main.rs']
    for p in [None]+ROOTED:
        for g in rnd.sample(GLOBS,7):
            i={'pattern':'x'}
            if p is not None: i['path']=p
            if g is not None: i['glob']=g
            add('Grep',i,rnd.choice(CWDS))
            i={}
            if g is not None: i['pattern']=g
            if p is not None: i['path']=p
            add('Glob',i,rnd.choice(CWDS))
    for g in GLOBS:
        for c in CWDS:
            if rnd.random()<.5: add('Glob',{'pattern':g} if g is not None else {},c)
            if rnd.random()<.5: add('Grep',{'pattern':'x','glob':g} if g is not None else {'pattern':'x'},c)
    # --- команды: чтение одного файла
    def quote(p):
        k=rnd.random()
        if ' ' in p or k<.3: return rnd.choice(['"%s"','"%s"',"'%s'"])%p
        return p
    def target():
        return rnd.choice(ROOTED) if rnd.random()<.55 else rnd.choice(RELS)
    num=lambda: str(rnd.choice([0,1,2,3,5,10,40,200,-1,'x','','+5','05','99999999999999999999','9223372036854775807','٣']))
    def read_cmd():
        f=quote(target()); n=num(); m=num()
        return rnd.choice([f'cat {f}',f'cat {f}',f'cat -n {f}',f'head {f}',f'head -n {n} {f}',f'head -n{n} {f}',f'head -{n} {f}',f'tail {f}',f'tail -n {n} {f}',f'tail -{n} {f}',f'tail -f {f}',f'head -n 5 {f} {quote(target())}',f'cat {f} {quote(target())}',
         f"sed -n '{n}p' {f}",f"sed -n '{n},{m}p' {f}",f"sed -n '{n},$p' {f}",f"sed -n '$p' {f}",f"sed '{n}q' {f}",f'sed -n "{n},{m}p" {f}',f'sed -n {n},{m}p {f}',f"sed -n -e '{n},{m}p' {f}",f"sed --quiet '{n} , {m} p' {f}",f"sed -i 's/a/b/' {f}",f"sed 's/a/b/' {f}",f"sed -e '{n}q' -n {f}",f"sed -n {f}",
         f"awk 'NR<{n}' {f}",f"awk 'NR>={n} && NR<={m}' {f}",f"awk 'NR=={n},NR=={m}' {f}",f"awk '1' {f}",f"awk '{{print}}' {f}",f"awk '{{print $0}}' {f}",f"awk 'NR>{n}{{print $0}}' {f}",f"awk '' {f}",f"awk -F: '{{print $1}}' {f}",f"awk 'NR=={n}' {f}",f"awk 'NR>{n} && NR<{m} {{print}}' {f}",
         f'CAT {f}',f'cat  {f} ',f'  cat {f}',f'\tcat {f}',f'cat\t{f}',f'cat <{f}',f'cat {f} | head',f'cat {f} > /tmp/x',f'cat "$F"',f'cat {f}; ls',f'cat',f'cat -',f'head -n',f'head -c 5 {f}',f'type {f}',f'gc {f}',f'Get-Content {f}',f'Get-Content -Path {f} -TotalCount {n}',f'Get-Content {f} -Tail {n}',f'Get-Content -LiteralPath {f} -Raw',
         f'get-content {f} -Encoding UTF8 -First {n}',f'gc {f} -Last {n} -Head {m}',f'gc -Path',f'gc {f} -Wait',f'gc {f} | Select-String x',f'gc {f} -Force -NoNewline'])
    # --- команды: поиск
    def arg():
        t=target()
        k=rnd.random()
        if k<.15: return rnd.choice(['*.rs','src/*.rs','-r','--include=*.rs','.','..','./','/','~','~/proj','$HOME','${X}','`pwd`','*.epf','report_run_1.json','a.tmp','target','node_modules','TARGET',f'{A}/target/',f'{A}/*.rs'])
        return quote(t)
    def search_link():
        u=rnd.choice(['grep -rn "x"','grep -rn x','grep x','rg x','rg -n "a b"','find','find .','ls','ls -la','ls -l','grep -E "a|b"',"grep -E 'a;b && c'",'git grep x','GREP x','Ls','cargo build','echo hi','rg',
         'select-string x','sls -Pattern x -Path','Get-ChildItem','gci','gci -Recurse','dir','dir /s','findstr /s x','Get-ChildItem -Path','ls -Recurse'])
        k=rnd.choice([0,1,1,1,2]); s=' '.join([u]+[arg() for _ in range(k)])
        if rnd.random()<.12: s+=rnd.choice([' 2>/dev/null',' > /tmp/out',' -name "*.rs"',' -name x -type f',' < /dev/null',' &',' 2>&1'])
        return s
    def cd_link():
        t=rnd.choice(ROOTED+RELS+CWDS[1:]); q=quote(t)
        return rnd.choice([f'cd {q}',f'cd {q}',f'cd {q}','cd','cd ~','cd ~/proj','cd -','cd ..','cd ../..','cd $X','cd "$ROOT"',f'pushd {q}','popd',f'Set-Location {q}',f'Set-Location -Path {q}',f'sl {q}',f'cd /d {q}','Set-Location',f'Push-Location -LiteralPath {q}','Pop-Location',f'CD {q}','cd /','cd //','cd src','cd ./src','cd src/','cd target','cd ~root'])
    def var_link():
        n=rnd.choice(['X','ROOT','root','r','rr','X1','имя']); v=quote(rnd.choice(ROOTED+RELS+['$X','a b','`x`','']))
        return rnd.choice([f'{n}={v}',f'{n}={v}',f'${n} = {v}',f'${n}={v}',f'{n} = {v}',f'export {n}={v}',f'{n}={v} grep x .'])
    def use_var():
        n=rnd.choice(['X','ROOT','root','r','rr','X1','имя','rrr'])
        return rnd.choice([f'grep -rn x ${n}',f'grep -rn x "${{{n}}}/src"',f'cd ${n}',f'ls ${n}/src',f'rg x "${n}"',f'sls x ${n}',f'cat ${n}/Cargo.toml',f'gci ${n}'])
    def chain():
        k=rnd.choice([1,1,2,2,3,4]); parts=[]
        for _ in range(k): parts.append(rnd.choice([search_link,search_link,search_link,cd_link,cd_link,var_link,use_var,read_cmd])())
        out=parts[0]
        for p in parts[1:]: out+=rnd.choice([' && ',' && ','; ',' || ','\n',' | ','&&',';',' ; '])+p
        k=rnd.random()
        if k<.08:
            t=rnd.choice(['EOF',"'EOF'",'"EOF"','-EOF','- EOF',"'к м'",'\\EOF','']); out=f'cat > x.txt <<{t}\n{search_link()}\n{cd_link()}\n{rnd.choice(["EOF"," EOF ","eof","к м"])}\n{out}'
        elif k<.12:
            q=rnd.choice(["'",'"']); out=f'$m = @{q}\n{search_link()}\n{q}@\n{out}'
        elif k<.15: out=out.replace(' ','  ')
        elif k<.17: out=out.replace('\n','\r\n')+'\r\n'
        elif k<.19: out=out.replace('/','\\')
        elif k<.21: out=out[:rnd.randrange(len(out)+1)]
        return out
    for _ in range(commands):
        add(rnd.choice(['Bash','Bash','Bash','PowerShell']), {'command':(read_cmd if rnd.random()<.45 else chain)()}, rnd.choice(CWDS))
    # --- поиск с ключами: где значение ключа, где образец, а где путь
    KEYS=['-r','-n','-rn','-E','-e','-F','-rnE','-rne','-ex','-A','-A3','-C 3','-c','-f','-t','-g','-uu','-T','-','--','--include','--include=*.rs','--color','--color=auto','--regexp','--regexp=x','--file','--files','--label','--pre','--type-add','--sort','--engine',
     '-H','-L','-P','-O3','-O','-D','-dsx','-X','-name','-path','-prune','!','\\(','\\)','(','-Path','-LiteralPath','-Pattern','-Filter','-Include','-Exclude','-Recurse','/s','-x=y']
    def keyed():
        words=[rnd.choice(['grep','grep','rg','rg','find','find','GREP','ls','sls','select-string','findstr','gci','Get-ChildItem'])]
        for _ in range(rnd.choice([1,2,3,3,4,5])):
            k=rnd.random()
            if k<.45: words.append(rnd.choice(KEYS))
            elif k<.75: words.append(quote(rnd.choice(['x','/api','//TODO','3','*.rs','/src/*','utf8','a b','','x,','/x,',','])))
            else: words.append(quote(rnd.choice([A,U,'/etc/hosts','/srv/other dir','src','.','src/main.rs',f'{A}/src','c:/other','~/x',f'{A}/target','$v','${v}/a','$vя','$v1'])))
        out=' '.join(words)
        return rnd.choice(['','','','v=/srv/other; ',f'v={A}; ','v="/api"; v1=$v; ','v=-e; '])+out+rnd.choice(['','','','','"',' | head'])
    for _ in range(commands//3):
        add(rnd.choice(['Bash','Bash','PowerShell']), {'command':keyed()}, rnd.choice([A,A,A,f'{A}/src',U,'/',None]))
    # --- форма ввода
    base={'tool_name':'Bash','tool_input':{'command':'grep x src'},'cwd':A}
    odd=[None,0,1,-1,1.5,True,[],{},'',[1],{'a':1},'x'*5000]
    for k in ('tool_name','tool_input','cwd'):
        for v in odd: cases.append(('форма',json.dumps(dict(base,**{k:v})).encode()))
        d=dict(base); del d[k]; cases.append(('форма',json.dumps(d).encode()))
    for t,fs in {'Read':['file_path','limit','offset'],'Grep':['path','glob','pattern'],'Glob':['path','pattern'],'Bash':['command'],'PowerShell':['command']}.items():
        for f in fs:
            for v in odd: cases.append(('форма',json.dumps({'tool_name':t,'tool_input':{'file_path':f'{A}/src/main.rs',f:v},'cwd':A}).encode()))
    for t in ('Edit','Write','Task','read','BASH','mcp__x__read_file'): add('прочие',{'file_path':f'{A}/src/main.rs','command':'grep x .'},A,{'tool_name':t})
    good=[c for _,c in cases]
    for s in [b'',b' ',b'\n',b'null',b'[]',b'{}',b'1',b'"x"',b'\xff\xfe',b'\xef\xbb\xbf'+good[5],good[5]+b' x',good[5]+b'\n\n',good[5]+good[6],b'['*100000,b'{"a":'*100000,b'{"tool_name":"Read","tool_name":"Bash","tool_input":{"command":"ls"},"cwd":"'+A.encode()+b'"}',
              b'{"tool_name":"Read","tool_input":{"file_path":"\\ud800"}}',b'{"tool_name":"Read","tool_input":{"file_path":"'+A.encode()+b'/src/main.rs\\u0000"}}',b'{"tool_name":"Read","tool_input":{"file_path":"'+A.encode()+b'/src/'+b'x'*9000+b'"}}',b'{"tool_name":"Read","x":1e999}',b'{"tool_name":"Read","x":NaN}']:
        cases.append(('форма',s))
    for _ in range(spoiled):
        g=bytearray(rnd.choice(good)); k=rnd.random()
        if k<.2: g=bytearray(rnd.randbytes(rnd.randrange(400)))
        elif k<.45: g=g[:rnd.randrange(len(g)+1)]
        else:
            for _ in range(rnd.choice([1,1,2,5,20])):
                at=rnd.randrange(len(g)) if g else 0
                r=rnd.random()
                if r<.4 and g: g[at]=rnd.randrange(256)
                elif r<.7 and g: g[at]=rnd.choice(b'"\\/{}[]:,$`\'~|&;<>*? \n')
                elif r<.85 and g: del g[at]
                else: g[at:at]=rnd.choice([b'"',b'\\',b'\xd1',b'/',b'..',b'$X',b'\\u0416',b'\xd0\x96'])
        cases.append(('порча',bytes(g)))
    return cases, rnd
