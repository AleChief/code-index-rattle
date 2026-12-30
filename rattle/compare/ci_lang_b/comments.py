#!/usr/bin/env python3
"""comments.py ПАПКА НАЧАЛО СКОЛЬКО СПИСОК.txt: копии СКОЛЬКО случайных файлов из списка, где часть пробелов
заменена комментариями, а часть переводов строк убрана или добавлена. Код остаётся допустимым, а комментарии
оказываются там, где в настоящих файлах их почти нет. Дальше — `compare.py ПАПКА`."""
import os, random, re, sys
folder, seed, count, name = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
random.seed(seed); os.makedirs(folder, exist_ok=True)
files = [x for x in open(name).read().split('\n') if x and os.path.isfile(x) and os.path.getsize(x) < 60000]
for i, path in enumerate(random.sample(files, min(count, len(files)))):
    text = open(path, 'rb').read().decode(errors='replace'); html = path.lower().endswith(('html', 'htm'))
    share = random.choice([0.01, 0.03, 0.1])
    def replace(m):
        if random.random() > share: return m[0]
        if html: return random.choice([' <!-- c -->', '<!-- <a id=x> -->\n', '\n', '  '])
        kinds = [' /* c */ ', ' /* c\n */ ', '/* c */', ' // c\n', '\n// c\n', '\n\n', ' /** c */ ', '\n/// c\n']
        return random.choice(kinds) + (m[0] if '\n' in m[0] else '')
    text = re.sub(r'\s+', replace, text)
    if random.random() < 0.3: text = text.rstrip() + random.choice(['', ' // c', '\n// c', ' /* c */'])
    open(os.path.join(folder, f'{i:05}_{os.path.basename(path)}'), 'w', encoding='utf-8', newline='').write(text)
