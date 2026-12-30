#!/usr/bin/env python3
"""sorted_copy.py ОТКУДА КУДА — копия на tmpfs, где readdir отдаёт имена по возрастанию.
tmpfs перечисляет новые записи первыми, поэтому создаём от больших имён к меньшим."""
import os, shutil, sys
def copy(src,dst):
    os.mkdir(dst)
    for name in sorted(os.listdir(os.fsencode(src)),reverse=True):
        if name in (b'.git',b'.code-index'): continue
        s=os.path.join(os.fsencode(src),name); d=os.path.join(os.fsencode(dst),name)
        if os.path.isdir(s) and not os.path.islink(s): copy(s,d)
        else: shutil.copyfile(s,d,follow_symlinks=False)
src,dst=sys.argv[1:3]
copy(src,dst)
for d,_,_ in os.walk(os.fsencode(dst)):
    names=[e.name for e in os.scandir(d)]
    assert names==sorted(names),(d,names[:5])
print('ok',dst)
