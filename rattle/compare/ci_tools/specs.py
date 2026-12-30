"""Описания и схемы из tools/list: порт против живого оригинала.

specs.py ПРОГРАММА_СВЕРКИ — серверы уже запущены (servers.sh up)."""
import json, subprocess, sys
from mcp_client import Mcp

for port, aliases in ((18731, ['mini', 'mix', 'onec']), (18732, ['mini'])):
    listed = {tool['name']: tool for tool in Mcp(port).rpc('tools/list', {})['result']['tools']}
    done = subprocess.run([sys.argv[1], 'specs'] + aliases, capture_output=True, text=True, check=True)
    ours = json.loads(done.stdout)
    same = sum(listed[tool['name']] == tool for tool in ours)
    print('репозиториев', len(aliases), 'инструментов', len(ours), 'совпало', same)
