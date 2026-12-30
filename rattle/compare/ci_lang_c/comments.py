#!/usr/bin/env python3
"""comments.py ПАПКА НАЧАЛО СКОЛЬКО СПИСОК.txt: копии СКОЛЬКО случайных файлов из списка, в которые между словами и
знаками вставлены комментарии, переводы строк и пробелы, а для BSL — ещё и директивы. Строки, комментарии и директивы
самих файлов не трогаются. Дальше — `compare.py --clean ПАПКА`: файлы, где оригинал споткнулся, не сравниваются."""
import os, random, re, sys
TEXT = r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\''
LINE = r'"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\''
BLOCK = r'//[^\n]*|/\*.*?\*/'
KEEP = {  # что не трогать
    'bsl': r'"(?:[^"\n]|""|\n\s*(?://[^\n]*\n\s*)*\|)*"|\'[^\'\n]*\'|//[^\n]*|^[ \t]*[#&](?:"(?:[^"\n]|""|\n\s*(?://[^\n]*\n\s*)*\|)*"|[^\n])*',
    'c': r'R"([^(\n]*)\(.*?\)\1"|' + BLOCK + r'|^[ \t]*#(?:\\\r?\n|[^\n])*|' + LINE,
    'cs': r'"""+.*?"""+|\$?@\$?"(?:[^"]|"")*"|' + BLOCK + r'|^[ \t]*#[^\n]*|' + LINE,
    'php': r'\A.*?<\?(?:php\b|=)|\?>.*?(?:<\?(?:php\b|=)|\Z)|<<<[ \t]*[\'"]?(\w+)[\'"]?\n.*?^\s*\1\b|#(?!\[)[^\n]*|' + BLOCK + '|' + TEXT,
    'rb': r'[ \t]+do\b|^=begin\b.*?^=end\b|^__END__.*|<<[~-]?[\'"]?([A-Z]\w*)[\'"]?.*?^\s*\1\b|%[wWiIqQr]?[(\[{|!].*?[)\]}|!]|/(?:\\.|[^/\\\s])(?:\\.|[^/\\\n])*/|#[^\n]*|' + TEXT,
    'swift': r'#*""".*?"""#*|' + BLOCK + r'|^[ \t]*#(?:if|else|endif|elseif)[^\n]*|' + LINE}
C = [' /* c */ ', ' /* c\n */ ', '/* c */', ' // c\n', '\n// c\n', '\n\n', '\n', ' ', ' /** c */ ', '\n/// c\n', '/* f(x) { */']
ADD = {
    'bsl': ['\n', '\n\n', ' // к\n', '\n// к\n', '\t', ' ', '\n// "к\n', '\n\t// Процедура А()\n\t// КонецПроцедуры\n', '//\n'],
    'c': C, 'cs': C + ['\n#region r\n', '\n#endregion\n'], 'php': C + [' # c\n', '\n#c\n'],
    'rb': ['\n', '\n\n', ' # c\n', '\n# c\n', ' ', ' \\\n', '\n=begin\nc\n=end\n', '# def x\n'],
    'swift': C + [' /* a /* b */ c */ ']}
PRE = ['\n#Область Т\n', '\n#КонецОбласти\n', '\n#Если Сервер Тогда\n', '\n#КонецЕсли\n', '\n#Если Клиент И Не ВебКлиент Тогда\n', '\n#Иначе\n',
       '\n#Region T // к\n', '\n#EndRegion\n']
SAME = {'os': 'bsl', 'h': 'c', 'cc': 'c', 'cpp': 'c', 'cxx': 'c', 'hpp': 'c', 'hxx': 'c', 'hh': 'c', 'php5': 'php', 'phtml': 'php'}
SIGN = r'[=!<>+\-*/%&|^?:~.]'  # составные знаки не разрываем
GAP = re.compile(r'\s+|(?<=[(),;{}\[\]])|(?=[(),;{}\[\]])|(?<![\d.])(?=\.(?![.\d]))|(?<=[\w)\]]\.)(?=[^\W\d])|'
                 r'(?<!' + SIGN + r')(?==(?!' + SIGN + r'))|(?<=[^=!<>+\-*/%&|^?:~.]=)(?!' + SIGN + ')')

def near(text, share):
    """BSL: комментарии там, где ошибиться легче всего, — в заголовках методов, у директив и аннотаций."""
    lucky = lambda: random.random() < share * 5
    note = lambda: random.choice([' // к\n', '\n// к\n', '\n\n', ' // "к\n', ' // Процедура А() Экспорт\n', '\n// #Если\n', '\n\t//\n// )\n'])
    def header(m):
        return re.sub(r'(?<=[(),=])|(?=[(),=])|(?<=\s)(?=\S)', lambda _: note() if lucky() else '', m[0]) + (note() if lucky() else '')
    text = re.sub(r'(?im)^[ \t]*(?:процедура|функция|procedure|function)\s[^\n"\'/|]*$', header, text)
    text = re.sub(r'(?m)^[ \t]*&\w+[ \t]*\([ \t]*"[^"\n]*"[ \t]*\)', lambda m: re.sub(r'(?<=[(])|(?=[()])', lambda _: note() if lucky() else '', m[0]), text)
    ends = lambda m: note() if lucky() and m[0].count('"') % 2 == 0 else ''  # строка может продолжаться на следующей
    return re.sub(r'(?m)^[ \t]*[#&][^\n]*$', lambda m: (note() if lucky() else '') + m[0] + ends(m), text)

def change(text, kind, share):
    add = ADD[kind] + (PRE if kind == 'bsl' and random.random() < 0.3 else [])
    noted = [False]
    one = random.choice([None, random.choice(add)])  # половина файлов — вставки одного вида
    def insert(m):
        if random.random() > (share if m[0] else share / 4): return m[0]
        new = one or random.choice(add)
        if m.start() == 0 and noted[0] and '/*' in new: new = '\n' + new  # в конце `// …` блок не вставить
        if kind == 'swift':
            if '\n' in new and m.string[m.end():m.end() + 1] in '([': return m[0]  # перенос перед скобкой меняет смысл
            if m.string[m.end():m.end() + 1] in ('!', '?') and not m[0]: return ''  # `x!` пишется слитно
            if m.string[m.start() - 1:m.start()] in '=+-*/%<>!?&|^~': new = ' ' + new  # `=/*` для оригинала — один знак
        return new + (m[0] if '\n' in m[0] or random.random() < 0.5 else '')
    if kind == 'bsl': text = near(text, share)
    out = []; at = 0
    for m in re.finditer(KEEP[kind], text, re.S | re.M):
        out.append(GAP.sub(insert, text[at:m.start()])); kept = m[0]; at = m.end(); noted[0] = kept.startswith(('//', '#'))
        if kind == 'bsl' and kept[0] == '"' and '\n' in kept and random.random() < 0.2:  # комментарий внутри строки с `|`
            kept = kept.replace('\n', random.choice(['\n// к\n', '\n\n', '\n\t// "к"\n']), 1)
        out.append(kept)
    out.append(GAP.sub(insert, text[at:]))
    return ''.join(out)

if __name__ == '__main__':
    folder, seed, count, name = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    random.seed(seed); os.makedirs(folder, exist_ok=True)
    files = [x for x in open(name).read().split('\n') if x and os.path.isfile(x) and 0 < os.path.getsize(x) < 60000]
    for i, path in enumerate(random.sample(files, min(count, len(files)))):
        kind = path.rsplit('.', 1)[-1].lower(); kind = SAME.get(kind, kind)
        text = open(path, 'rb').read().decode(errors='replace').replace('\r\n', '\n')
        text = change(text, kind, random.choice([0.003, 0.01, 0.03, 0.1]))
        if random.random() < 0.1: text = text.replace('\n', '\r\n')
        open(os.path.join(folder, f'{i:05}_{os.path.basename(path)}'), 'w', encoding='utf-8', newline='').write(text)
