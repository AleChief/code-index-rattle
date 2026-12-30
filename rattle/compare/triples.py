"""Ищет файлы, на которых разбор медленный или прожорливый: повторы случайных 1–4 лексем по 200 КБ.

    python3 triples.py ПУТЬ/К/ci_mcp РАСШИРЕНИЕ СЕКУНД ЗЕРНО

Расширения: cs cpp c bsl java js ts tsx py go rs rb php swift html. Находок быть не должно."""
import os
import random
import resource
import shutil
import subprocess
import sys
import tempfile
import time
b,ext,limit,seed=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); random.seed(seed); N=200_000
W=tempfile.mkdtemp()+"/w"
COMMON="( ) [ ] { } < > , ; : . :: = == => -> + - * / & && | || ? ! ~ % ^ # @ $ \\ a b1 1 1.5 0x \" ' ` \n // /* */ ... <= >= << >> \"a\" 'a'".split(" ")
L={"cs":"class struct interface enum namespace using static public private void int string new var if else for while return async await get set => ?? ?. $\" @\" $@\" \"\"\" $$\"\"\" where partial operator delegate event is as in out ref switch case when record #if #endif #region [A] <T> /// () a.b() base this",
"cpp":"class struct enum namespace using template typename static const constexpr inline virtual void int auto operator decltype noexcept override public: private: ~A A:: a:: ::b <T> template<> requires concept extern \"C\" #define #if #else #endif #include R\"( )\" [[ ]] [&] () (*) a.b() a->b new delete return if else for while case default try catch co_await &&",
"c":"struct union enum typedef static const void int char * (*f) (*) extern #define #if #ifdef #else #elif #endif #include \\\n return if else for while do switch case goto sizeof __attribute__(( )) L\" a->b a(b) {0} .a= [1]",
"bsl":"Процедура Функция КонецПроцедуры КонецФункции Если Тогда ИначеЕсли Иначе КонецЕсли Для Каждого Из По Цикл КонецЦикла Пока Попытка Исключение КонецПопытки Возврат Новый Перем Экспорт Знач Асинх Ждать &НаСервере &НаКлиенте #Если #КонецЕсли #Область #КонецОбласти #Использовать А.Б() А(1) ?( '20200101' \"а \"\" | ~М: Перейти Не И Или",
"java":"class interface enum record @interface @A @A() package import static public private final abstract void int new return if else for while switch case -> :: <T> <? extends ? super throws try catch finally instanceof var this super a.b() \"\"\" sealed permits default synchronized ... yield",
"js":"function => async await class extends static get set var let const import export from default new return if else for while do switch case try catch throw typeof ` ${ }` /a/ /[/ ?. ?? ... yield* #a a.b() a?.() x=> ()=>{} {a} :a <a> </a> of in \"use strict\"",
"ts":"function => async class extends implements interface type enum namespace declare abstract readonly public private static get set var let const import export from as satisfies keyof infer new return if <T> <T,> a<b> ` ${ }` /a/ ?. ?? !: ?: a:b |a &a [a:b] a.b() unique symbol is asserts",
"tsx":"<a> </a> <a/> <A.b <a b= {a} {...a} <> </> => function class const import export < > a<b> <T,> ` ${ }` return",
"py":"def class async await import from as return yield lambda if elif else: for while: try: except: finally: with: : \n \n\x20 \n\t @a f\" f' \"\"\" ''' r\" b' { } {{ a=1 a:b := * ** -> not in is None \\\n # a.b() print( global nonlocal match case",
"go":"package import func type struct interface map chan <- go defer select switch case default: if else for range return var const := []a [1]a *a ...a func() func(a) (a b) a.b() ` [T any] ~a a{} 'a' goto fallthrough",
"rs":"fn impl trait struct enum mod use pub crate self Self super where for in if else match loop while let mut ref const static unsafe async await move dyn type macro_rules! a! a!{ a!( a![ #[ #![ 'a <'a> <T> &'a |a| || ..= .. ? r#\" \"# b\" // /* a::b a::<b>() -> => as extern \"C\"",
"rb":"def end class module if unless while until do begin rescue ensure case when then yield return self @a @@a $a :a :\"a a: => -> |a| <<A <<~A <<-'A' %w( %q{ %r{ #{ / =begin =end .. ... && || &. :: ? ! a.b a() a= attr_accessor include lambda proc __END__ a? b!",
"php":"<?php ?> <?= function fn class interface trait enum namespace use extends implements public static const new return if else foreach while switch case match => -> ?-> :: $a $$a ${ {$ <<<A <<<'A' A; #[ # // /* include( require array( [ list( \\A \\ abstract final readonly ... & yield try catch",
"swift":"func class struct enum protocol extension actor var let init deinit subscript import public private static override mutating async await throws try try? guard if else for in while repeat switch case default: where return { $0 } \\( \"\"\" #\" \"# #if #endif @A @A() <T> -> => ?. ! ? inout some any associatedtype typealias operator a.b() [A:B] a<b>",
"html":"<a> </a> <div <p> <script> </script> <style> </style> <!-- --> <!DOCTYPE = a=\" a=' /> <br> &amp; & <svg> <? ?> <textarea> </textarea> <template> </ < id=\"a\" onclick=\"f()\" <![CDATA[ ]]>"}
T=COMMON+L[ext].split(" ")
def piece():
    k=random.choice((1,2,2,3,3,3,4)); s=[random.choice(T) for _ in range(k)]; j=random.choice(("",""," ","\n")); return j.join(s)+random.choice((""," ","\n"))
def make():
    p=piece(); body=p*(N//max(1,len(p.encode())))
    if random.random()<.35: body=piece()*random.choice((1,3))+body
    if random.random()<.35: q=piece(); body=body[:len(body)//2]+q*(N//2//len(q.encode()))
    if ext=="php" and not body.startswith("<?"): body="<?php "+body
    return p,body
def run(files):
    shutil.rmtree(W,True); os.makedirs(W+"/p"); os.makedirs(W+"/h")
    for i,(p,x) in enumerate(files): open(f"{W}/p/f{i}.{ext}","w").write(x)
    q=subprocess.Popen(["timeout","60",b,"index",W+"/p"],env=dict(os.environ,CODE_INDEX_HOME=W+"/h"),stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_AS,(4<<30,4<<30)))
    _,st,ru=os.wait4(q.pid,0); q.returncode=0; return os.waitstatus_to_exitcode(st),ru.ru_utime,ru.ru_maxrss//1024
end=time.time()+limit; n=0; found=[]; worst=0; most=0
while time.time()<end:
    fs=[make() for _ in range(12)]; n+=12; c,t,m=run(fs); worst=max(worst,t); most=max(most,m)
    if c or t>4 or m>700:
        for f in fs:
            c,t,m=run([f])
            if c or t>1.2 or m>250: found.append((c,round(t,1),m,repr(f[1][:60]),repr(f[1][len(f[1])//2+100:][:50])))
shutil.rmtree(W,True); print(f"{ext}: файлов {n}, худшая дюжина {worst:.1f} с, {most} МБ, находок {len(found)}"); [print("   ",*f) for f in found[:12]]
