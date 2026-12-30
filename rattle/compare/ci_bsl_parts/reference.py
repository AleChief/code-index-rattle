#!/usr/bin/env python3
"""reference.py [--reuse] [-q] ПАПКА... — таблицы ci_bsl_parts против базы оригинала.

Папку индексирует `bsl-indexer index --force` (путь — в BSL_INDEXER), базу он пишет в
ПАПКА/.code-index; с --reuse берётся готовая. Строки объектов и связи по реквизитам порт
получает из этой же базы, остальное собирает сам. Каждая папка сверяется дважды: с
паспортами макетов из базы и без них. Программу порта даёт `cargo build` в этой папке,
другой путь к ней — в DUMP.

Порядок строк оригинал берёт у файловой системы. Чтобы сверить и его, сделайте копию
через sorted_copy.py. Испорченные копии делает mutate.py.

Код возврата: 0 — строки совпали, 1 — есть расхождения. Порядок строк на код не влияет.
"""
import collections, json, os, sqlite3, subprocess, sys, tempfile, unicodedata
from xml.parsers import expat
HERE=os.path.dirname(os.path.abspath(__file__))
INDEXER=os.environ.get('BSL_INDEXER','bsl-indexer')
BIN=os.environ.get('DUMP',HERE+'/target/debug/ci_bsl_parts_reference')
KINDS={'subsystem_content','exchange_plan_content','defined_type_content','functional_option_location','functional_option_content','dcs_query'}
T={
 'metadata_objects':'full_name,meta_type,name,synonym,attributes_json,synonyms_json,sub_config',
 'data_links':'from_object,from_path,to_object,link_kind,is_composite,is_universal,to_object_key',
 'metadata_parse_issues':'path,layer,owner,message',
 'metadata_forms':'owner_full_name,form_name,handlers_json,source_paths_json,parse_errors_json',
 'event_subscriptions':'name,event,handler_module,handler_proc,sources_json,owner,source_path,type_sets_json,warnings_json,adopted',
 'subscription_defined_types':'owner,name,types_json',
 'role_rights':'role_name,object_name,right_name,object_name_key',
 'role_rights_flags':'role_name,set_for_new_objects,set_for_attributes_by_default,independent_rights_of_child_objects',
 'role_rights_details':'role_name,object_name,object_name_key,right_name,granted',
 'dcs_schemas':'template_full_name,owner_full_name,title,content_file,data_sets_json,links_json,calculated_fields_json,totals_json,parameters_json,variants_json,templates_count,data_sets_count,fields_count,links_count,calculated_fields_count,totals_count,parameters_count,variants_count,nested_schemas_json',
 'dcs_datasets':'template_full_name,data_set_name,kind,data_source,object_name,query_text,fields_json,parent_set,parent_id,nested_schema',
}
def rows(c,t):
    order='id'
    cols=[r[1] for r in c.execute(f'pragma table_info({t})')]
    if 'id' not in cols:
        try: c.execute(f'select rowid from {t} limit 1'); order='rowid'
        except sqlite3.OperationalError: order=None
    q=f'select {T[t]} from {t}'+(f' order by {order}' if order else '')
    out=[list(r) for r in c.execute(q)]
    if t=='dcs_datasets':
        ids={r[0]:i for i,r in enumerate(c.execute(f'select id from {t} order by id'))}
        for r in out: r[8]=None if r[8] is None else ids[r[8]]
    return out,order is not None
def load(repo,reuse=False):
    if not (reuse and os.path.exists(repo+'/.code-index/index.db')):
        with tempfile.TemporaryDirectory() as home:
            env=dict(os.environ,HOME=home)
            p=subprocess.run([INDEXER,'index','--force',repo],env=env,capture_output=True,text=True)
        if p.returncode: print(p.stdout[-2000:],p.stderr[-2000:]); raise SystemExit('indexer failed')
    c=sqlite3.connect(repo+'/.code-index/index.db')
    names={r[0] for r in c.execute("select name from sqlite_master where type='table'")}
    if 'metadata_forms' not in names: return None,None
    ref={t:(rows(c,t) if t in names else ([],True)) for t in T}
    files=[r[0] for r in c.execute('select path from files')]
    return ref,files
def run(repo,ref,files,templates):
    objs=[r for r in ref['metadata_objects'][0] if templates or r[1]!='Template']
    links=[r for r in ref['data_links'][0] if r[3] not in KINDS]
    data={'root':repo,'files':files,
      'objects':[dict(zip(T['metadata_objects'].split(','),r)) for r in objs],
      'links':[dict(zip(T['data_links'].split(','),r)) for r in links]}
    with tempfile.TemporaryDirectory() as d:
        json.dump(data,open(d+'/in.json','w'),ensure_ascii=False)
        p=subprocess.run([BIN,d+'/in.json',d+'/out.json'],capture_output=True,text=True)
        if p.returncode: print(p.stderr); raise SystemExit('dump failed')
        return json.load(open(d+'/out.json')),p.stderr.strip()
def damaged(repo,path):
    """Повреждён ли файл на самом деле: решает expat, а не порт."""
    try:
        with open(os.path.join(repo,path),'rb') as f: expat.ParserCreate().Parse(f.read(),True)
    except (OSError,expat.ExpatError): return True
    return False
CUT='файл оборван, не закрыто элементов'
NAMES={'full_name','name','from_object','to_object','to_object_key','owner','owner_full_name','form_name','role_name','template_full_name'}
MIXED={'warnings_json','types_json'}
def in_nfc(rows,names):
    """Имена из папок в разложенной форме порт приводит к NFC, пути оставляет (DIFFERENCES.md)."""
    for t,(lines,_) in rows.items():
        at=[i for i,c in enumerate(T[t].split(',')) if c in names]
        for r in lines:
            for i in at: r[i]=unicodedata.normalize('NFC',r[i]) if r[i] else r[i]
def drop_marks(repo,ref,out):
    """Порт говорит о повреждении там, где оригинал молчит (DIFFERENCES.md, «Повреждённые файлы»). Верные отметки
    убираются из строк порта, всё прочее в строке сверяется; отметка о целом файле остаётся расхождением."""
    count=0; known={json.dumps(r) for r in ref['metadata_parse_issues'][0]}
    silent={(r[0],r[1]):r for r in ref['metadata_forms'][0] if r[4] is None}
    for r in out['metadata_forms']:
        if r[4] and (r[0],r[1]) in silent and all(damaged(repo,e['path']) for e in json.loads(r[4])):
            # Пустой Form.xml оригинал числит среди источников формы, порт - среди ошибок.
            own=silent[(r[0],r[1])][3]
            if r[3] and own and sorted(json.loads(r[3])+[e['path'] for e in json.loads(r[4])])==sorted(json.loads(own)): r[3]=own
            r[4]=None; count+=1
    for r in out['event_subscriptions']:
        rest=[w for w in json.loads(r[8] or '[]') if not w.startswith(CUT) or not damaged(repo,r[6])]
        if len(rest)<len(json.loads(r[8] or '[]')): r[8]=json.dumps(rest,ensure_ascii=False,separators=(',',':')) ; count+=1
    for r in out['subscription_defined_types']:
        types=json.loads(r[2]); rest=[w for w in types['warnings'] if not w.startswith(CUT)]
        file=os.path.join(r[0],'DefinedTypes',r[1]+'.xml')
        if len(rest)<len(types['warnings']) and damaged(repo,file):
            types['warnings']=rest; r[2]=json.dumps(types,ensure_ascii=False,separators=(',',':')); count+=1
    for r in list(out['metadata_parse_issues']):
        if json.dumps(r) not in known and r[3]=='файл прав пуст' and damaged(repo,r[0]): out['metadata_parse_issues'].remove(r); count+=1
    return count
def compare(repo,ref,out,total,quiet=False):
    in_nfc(ref,NAMES|MIXED); in_nfc({t:(out[t],None) for t in T},MIXED)
    bad=0; marks=drop_marks(repo,ref,out)
    if marks and not quiet: print(f'  отметок о повреждениях сверх оригинала: {marks}')
    for t in T:
        want,ordered=ref[t]; got=out[t]
        if t=='metadata_objects': want=[r for r in want if r[1]=='Template']; got=[r for r in got if r[1]=='Template']
        if t=='data_links': want=[r for r in want if r[3] in KINDS]; got=[r for r in got if r[3] in KINDS]
        if t=='metadata_parse_issues': want=[r for r in want if r[1]=='rights']
        a=collections.Counter(json.dumps(r,ensure_ascii=False) for r in want); b=collections.Counter(json.dumps(r,ensure_ascii=False) for r in got)
        miss=list((a-b).elements()); extra=list((b-a).elements())
        same=(want==got) if ordered else (sorted(map(str,want))==sorted(map(str,got)))
        n=max(len(miss),len(extra)); bad+=n
        x=total.setdefault(t,[0,0,0]); x[0]+=len(want); x[1]+=n; x[2]+=0 if same or n else 1
        if not quiet: print(f'  {t:28} эталон {len(want):7} наших {len(got):7} расхождений {n:5} порядок {"совпал" if same else "ДРУГОЙ"}')
        for r in miss[:4]: print('    нет  ',repo, r[:700])
        for r in extra[:4]: print('    лишн.',repo, r[:700])
    return bad
if __name__=='__main__':
    args=sys.argv[1:]; reuse='--reuse' in args; quiet='-q' in args
    total={}; worst=0
    for repo in [a for a in args if not a.startswith('-')]:
        repo=os.path.abspath(repo)
        ref,files=load(repo,reuse)
        if ref is None: print(repo,'— оригинал не считает папку выгрузкой 1С'); continue
        for templates in (True,False):
            out,log=run(repo,ref,files,templates)
            if not quiet: print(repo,'(макеты',('из перечня)' if templates else 'свои)'),log)
            bad=compare(repo,ref,out,total if templates else {},quiet or not templates)
            worst+=bad
            if not templates: print(repo,'со своими паспортами макетов: расхождений',bad)
    print('ИТОГО (строк, расхождений, репо с другим порядком)')
    for t,x in total.items(): print(f'  {t:28} {x[0]:8} {x[1]:6} {x[2]:4}')
    sys.exit(1 if worst else 0)
