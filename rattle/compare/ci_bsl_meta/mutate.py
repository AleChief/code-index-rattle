#!/usr/bin/env python3
"""mutate.py SEED РЕЖИМ ВЫХОД ИСТОЧНИК...: случайно испорченная выгрузка.
РЕЖИМ xml: первый источник — основа, остальные — расширения. РЕЖИМ edt — то же для src."""
import os, random, re, shutil, sys, unicodedata
seed, mode, out = int(sys.argv[1]), sys.argv[2], sys.argv[3]
R = random.Random(seed)
def corrupt(b):
    k = R.randrange(16)
    n = len(b)
    if n == 0: return b
    p = R.randrange(n)
    if k == 0: return b[:p]
    if k == 1: return b[:p] + b[min(n, p + R.randrange(1, 60)):]
    if k == 2: return b[:p] + bytes([R.randrange(256)]) + b[p+1:]
    if k == 3: return b[:p] + R.choice([b"<", b">", b"&", b"&amp;", b"&#1055;", b"&bad;", b"<!--x-->", b"<![CDATA[ab]]>", b"\"", b"/", b"</a>", b"<Name>Z</Name>", b"<Item/>", b"<a b='c'>"]) + b[p:]
    if k == 4:
        t = [m.span() for m in re.finditer(rb"<[^<>]*>", b)]
        if t:
            s, e = R.choice(t); return b[:s] + b[e:]
    if k == 5:
        t = [m.span() for m in re.finditer(rb"<[^<>]*>", b)]
        if t:
            (s, e), (s2, e2) = R.choice(t), R.choice(t); return b[:s] + b[s2:e2] + b[e:]
    if k == 6:
        l = b.split(b"\n"); i = R.randrange(len(l)); del l[i:i + R.randrange(1, 6)]; return b"\n".join(l)
    if k == 7:
        l = b.split(b"\n"); i = R.randrange(len(l)); j = min(len(l), i + R.randrange(1, 40)); return b"\n".join(l[:j] + l[i:])
    try: s = b.decode("utf-8-sig")
    except UnicodeDecodeError: return b
    if k == 8: return s.encode("utf-16")
    if k == 9: return s.encode("utf-8")
    if k == 10: return s.encode("cp1251", "replace")
    if k == 11: return b"\xfe\xff" + s.encode("utf-16-be")
    if k == 12: return unicodedata.normalize("NFD", s).encode()
    if k == 13: return re.sub(r">([^<>\n]*[^<>\s][^<>]*)</", lambda m: "> " + m[1] + "\n </" if R.random() < .2 else m[0], s).encode()
    if k == 14: return re.sub(r">([^<>&\n]*[^<>\s&][^<>&]*)</", lambda m: R.choice([">&#x%x;%s</" % (ord(m[1][0]), m[1][1:]), "><![CDATA[%s]]></" % m[1], ">%s&amp;х</" % m[1], ">%s<!--к-->Я</" % m[1]]) if R.random() < .2 else m[0], s).encode()
    if k == 15: return b""
    return b
def dump_info(root):
    rows = []
    for d, ds, fs in os.walk(root):
        for f in fs:
            if f.endswith(".xml") and R.random() < .5:
                b = open(os.path.join(d, f), "rb").read()
                m = re.search(rb'uuid="([0-9a-f-]+)"', b)
                if m:
                    t = os.path.basename(d); u = m[1].decode()
                    rows.append((f"{t[:-1]}.{f[:-4]}", u, "%040x" % R.getrandbits(160)))
                    if R.random() < .5: rows.append((f"{t[:-1]}.{f[:-4]}.ObjectModule", u + ".0", "%040x" % R.getrandbits(160)))
                    if R.random() < .1: rows.append(rows[-1])
    x = ['<?xml version="1.0" encoding="UTF-8"?>', '<ConfigDumpInfo xmlns="http://v8.1c.ru/8.3/xcf/dumpinfo" format="Hierarchical" version="2.17">', "\t<ConfigVersions>"]
    for n, i, v in rows:
        a = [f'name="{n}"', f'id="{i}"', f'configVersion="{v}"']
        if R.random() < .05: del a[R.randrange(3)]
        if R.random() < .05: R.shuffle(a)
        if R.random() < .3: x.append(f"\t\t<Metadata {' '.join(a)}>\n\t\t\t<Metadata name=\"{n}.Attribute.А&amp;Б\" id=\"{i}x\"/>\n\t\t</Metadata>")
        else: x.append(f"\t\t<Metadata {' '.join(a)}/>")
    b = "\n".join(x + ["\t</ConfigVersions>", "</ConfigDumpInfo>"]).encode()
    return corrupt(b) if R.random() < .4 else b
def copy(src, dst, rate):
    for d, ds, fs in os.walk(src):
        ds[:] = sorted(x for x in ds if x != ".code-index"); fs.sort()
        rel = os.path.relpath(d, src)
        if R.random() < .03: rel = unicodedata.normalize("NFD", rel)
        t = os.path.normpath(os.path.join(dst, rel)); os.makedirs(t, exist_ok=True)
        for f in fs:
            if os.path.islink(os.path.join(d, f)): continue
            b = open(os.path.join(d, f), "rb").read()
            if len(b) > 3_000_000: continue
            main = f in ("Configuration.xml", "Configuration.mdo")
            if f.endswith((".xml", ".mdo")) and R.random() < (rate / 3 if main else rate):
                for _ in range(R.choice([1, 1, 1, 2, 3])): b = corrupt(b)
            g = f; x = R.random()
            if not main:
                if x < .02: continue
                if x < .05: g = unicodedata.normalize("NFD", f)
                elif x < .06: g = os.path.splitext(f)[0] + os.path.splitext(f)[1].upper()
            open(os.path.join(t, g), "wb").write(b)
WORDS = ["Forms", "Ext", "Commands", "Template", "Templates", "Form", "Subsystems", "src", "base", "CommonForms", "Catalogs", "Configuration", "Module", "CommonModules", "Roles", "Bots", "HTTPServices", "Tables", "extensions", "cfe", "Predefined", "Имя.с.точкой", ".скрытый", "пробел в имени", "node_modules", "target"]
def restructure(root):
    """Перестановки папок и файлов: переименования в служебные имена, копии, ссылки."""
    every = []
    for d, ds, fs in os.walk(root):
        for x in ds + fs: every.append(os.path.join(d, x))
    every.sort()
    for _ in range(R.randrange(5, 60)):
        a = R.choice(every)
        if not os.path.lexists(a): continue
        k = R.randrange(8); d = os.path.dirname(a); stem, ext = os.path.splitext(os.path.basename(a))
        if os.path.isdir(a): stem, ext = os.path.basename(a), ""
        w = R.choice(WORDS)
        try:
            if k == 0: os.rename(a, os.path.join(d, w + ext))
            elif k == 1 and not os.path.isdir(a):
                # Объект целиком получает служебное имя: описание и папка рядом.
                if os.path.isdir(os.path.join(d, stem)): os.rename(os.path.join(d, stem), os.path.join(d, w))
                os.rename(a, os.path.join(d, w + ext))
            elif k == 2 and os.path.isdir(a):
                b = R.choice(every)
                if os.path.isdir(b) and not b.startswith(a) and not a.startswith(b): shutil.copytree(a, os.path.join(b, R.choice([stem, w])), symlinks=True, dirs_exist_ok=True)
            elif k == 3 and not os.path.isdir(a):
                b = R.choice(every)
                if os.path.isdir(b): shutil.copy(a, os.path.join(b, stem + ext))
            elif k == 4: os.symlink(a, os.path.join(d, w + ext))
            elif k == 5:
                b = R.choice(every)
                os.rename(a, a + ".old"); os.symlink(b, a)
            elif k == 6 and os.path.isdir(a):
                open(os.path.join(a, R.choice(["Configuration.xml", "ConfigDumpInfo.xml", "Template", "Template.txt", "Template.", "Form.xml", "Module.bsl", "ObjectModule.bsl"])), "w").write("<a/>")
            elif k == 7:
                if os.path.isdir(a) and not os.path.islink(a): os.rmdir(a) if not os.listdir(a) else None
                else: os.chmod(a, 0o644); os.rename(a, os.path.join(d, stem + ext.swapcase()))
        except OSError: pass
def main():
    if os.path.exists(out): shutil.rmtree(out)
    os.makedirs(out)
    rate = R.choice([.1, .3, .6])
    srcs = sys.argv[4:]
    if mode == "xml":
        base = R.choice(["", "src/cf", "base", "Configuration"])
        ext = R.choice(["Extensions", "extensions", "exts", "src/cfe", "ext"])
        names = [base] + [f"{ext}/Расш{i}" for i in range(1, len(srcs))]
    else:
        base = R.choice(["src", "configuration/src", "conf/src"])
        ext = R.choice(["Extensions", "exts", "проекты"])
        names = [base] + [f"{ext}/Расш{i}/src" for i in range(1, len(srcs))]
    for s, n in zip(srcs, names):
        copy(s, os.path.join(out, n), rate)
        if mode == "xml" and R.random() < .8:
            open(os.path.join(out, n, "ConfigDumpInfo.xml"), "wb").write(dump_info(s))
    if seed >= 1000: restructure(out)
    if R.random() < .3:
        os.makedirs(out + "/.code-index", exist_ok=True)
        open(out + "/.code-index/config.json", "w").write(R.choice(['', '\ufeff']) + '{"exclude_dirs": ["%s"]%s' % (R.choice(["Forms", "Расш1", "Catalogs", "Ext"]), R.choice(["}", "}", "}", ', "max_files": 0, "нет такого": 1}',  ', "repo_language": null}'])))
main()
