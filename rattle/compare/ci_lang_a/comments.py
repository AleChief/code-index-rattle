#!/usr/bin/env python3
"""comments.py ПАПКА НАЧАЛО СКОЛЬКО СПИСОК.txt: копии СКОЛЬКО случайных файлов из списка (.py, .go, .java), куда
между лексемами вставлены комментарии, пробелы и переводы строк — там, где язык их допускает, и вне строк. Код
остаётся допустимым, а комментарии оказываются там, где в настоящих файлах их почти нет. Часть копий получает
концы строк CRLF. Дальше — `compare.py ПАПКА`."""
import io, os, random, re, sys, tokenize

BLOCK = [' /* c */ ', '/* c */', ' /** c */ ', ' /* f(1) { */ ', '\t', '  ']
LINES = ['\n', ' // c\n', '\n// c\n', '\n\n', ' /* c\n */ ', '\n/** c */\n', '\n/* c */\n\n']
LEXEMES = re.compile(r'''(?P<text>"""(?:\\.|[^\\])*?"""|`[^`]*`|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|//[^\n]*|/\*.*?\*/)'''
                     r'''|(?P<space>\s+)|(?P<word>[\w$.]+)|(?P<edge>[()\[\]{},;])|(?P<sign>.)''', re.S)

def braces(text, go, share):
    """Go и Java. В Go перевод строки безвреден только там, где не поставит точку с запятой."""
    out, before = [], ''
    for m in LEXEMES.finditer(text):
        kind = m.lastgroup
        if random.random() < share and (kind in ('space', 'edge') or before in tuple('()[]{},;')):
            free = not go or before in tuple('([{,;')
            insert = random.choice(BLOCK + LINES if free else BLOCK)
            if kind == 'space' and '\n' in m[0]: insert = random.choice(BLOCK + ([] if go and not free else LINES) + [' // c'])
            out.append(insert)
        out.append(m[0])
        if kind == 'space' and '\n' in m[0] and random.random() < share:
            out.append(random.choice(['// c\n', '\n', '/* c */\n', '/* c */ ', '\n// c\n\n', '/** c */\n']))
        if kind != 'space': before = m[0][-1]
    return ''.join(out)

def python(text, share):
    """Внутри скобок свободно всё, снаружи — продолжение строки, комментарий в конце и строки-комментарии.
    Переносы в скобках уходят далеко вправо, а строки-комментарии не ставятся после декоратора: иначе ошибается
    сама грамматика tree-sitter, и такой файл для сверки пропадает."""
    lines = text.splitlines(keepends=True)
    starts = [0]
    for line in lines: starts.append(starts[-1] + len(line))
    out, at, depth, decorator, fresh, far = [], 0, 0, False, True, ' ' * 60
    for t in tokenize.generate_tokens(io.StringIO(text).readline):
        begin, end = starts[t.start[0] - 1] + t.start[1], starts[t.end[0] - 1] + t.end[1]
        if t.type in (tokenize.INDENT, tokenize.DEDENT, tokenize.ENDMARKER) or end > len(text) or begin < at: continue
        gap = text[at:begin]; name = tokenize.tok_name[t.type]; inside = text_depth(python.state, name)
        middle = name.startswith('FSTRING_MIDDLE') or name.startswith('FSTRING_END')
        if random.random() < share and not middle and inside == 0:
            if t.type in (tokenize.NEWLINE, tokenize.NL): gap += random.choice(['  # c', ' ', ' # f(1):'])
            elif depth: gap += random.choice([' # c\n' + far, '\n' + far, f'\n{far}# c\n\n{far}', '  ', '\t'])
            elif gap.strip(' ') == '' and gap and not fresh: gap += random.choice(['  ', '\\\n', ' \\\n   ', '\t'])
        out += [gap, text[begin:end]]
        if t.type == tokenize.OP: depth += {'(': 1, '[': 1, '{': 1, ')': -1, ']': -1, '}': -1}.get(t.string, 0)
        if fresh and t.type not in (tokenize.NL, tokenize.COMMENT): decorator = t.string == '@'
        fresh = t.type in (tokenize.NEWLINE, tokenize.NL, tokenize.COMMENT) and depth == 0
        if t.type in (tokenize.NEWLINE, tokenize.NL) and random.random() < share and depth == 0 and not decorator:
            out.append(random.choice(['# c\n', '\n', '    # c\n', '        # c\n', '  \n', '# c\n\n', '\t# c\n', '\n\n    # f(1)\n']))
        at = end
    return ''.join(out) + text[at:]

python.state = [0]

def text_depth(state, name):
    """Внутри f-строк ничего не меняется: до Python 3.12 комментариев там не было."""
    if name == 'FSTRING_START': state[0] += 1; return state[0] - 1
    if name == 'FSTRING_END': state[0] -= 1
    return state[0]

def main():
    folder, seed, count, name = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    random.seed(seed); os.makedirs(folder, exist_ok=True)
    files = [x for x in open(name).read().split('\n') if x and os.path.isfile(x) and os.path.getsize(x) < 60000]
    for i, path in enumerate(random.sample(files, min(count, len(files)))):
        text = open(path, 'rb').read().decode(errors='replace').replace('\r\n', '\n')
        share = random.choice([0.01, 0.03, 0.1])
        try:
            python.state = [0]
            text = python(text, share) if path.endswith('.py') else braces(text, path.endswith('.go'), share)
        except (tokenize.TokenError, SyntaxError, IndentationError):
            continue
        if random.random() < 0.2: text = text.rstrip() + random.choice(['', '\n# c' if path.endswith('.py') else ' // c', '\n\n'])
        if random.random() < 0.1: text = text.replace('\n', '\r\n')
        open(os.path.join(folder, f'{i:05}_{os.path.basename(path)}'), 'w', encoding='utf-8', newline='').write(text)

main()
