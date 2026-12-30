import http.client, os, random, socket, sys, threading, time
host, port = '127.0.0.1', int(sys.argv[1]); threads = int(sys.argv[2]); count = int(sys.argv[3])
errors = []; times = []; lock = threading.Lock(); sent = [0, 0]
def work(n):
    rnd = random.Random(n); mine = []; done = 0; size = 0
    try:
        c = http.client.HTTPConnection(host, port, timeout=20)
        for i in range(count):
            kind = i % 4; t = time.perf_counter()
            if kind == 0:
                c.request('GET', '/health'); r = c.getresponse(); b = r.read(); ok = r.status == 200 and b == b'{"ok":true}'
            elif kind == 1:
                body = rnd.randbytes(rnd.choice([0, 1, 100, 5000, 70000])); c.request('POST', '/echo', body); r = c.getresponse(); b = r.read(); ok = r.status == 200 and b == body; size += len(b)
            elif kind == 2:
                parts = [rnd.randbytes(rnd.randint(1, 3000)) for _ in range(rnd.randint(1, 8))]
                c.request('POST', '/echo', iter(parts), {'Transfer-Encoding': 'chunked'}, encode_chunked=True); r = c.getresponse(); b = r.read(); ok = b == b''.join(parts); size += len(b)
            else:
                c.request('GET', '/events'); r = c.getresponse(); b = r.read(); ok = b == b''.join(b'data: {"n":%d}\n\n' % k for k in range(100))
            mine.append(time.perf_counter() - t); done += 1
            if not ok: raise Exception(f'kind {kind} status {r.status} len {len(b)}')
        c.close()
    except Exception as e: errors.append(repr(e))
    with lock: times.extend(mine); sent[0] += done; sent[1] += size
t = time.perf_counter(); ts = [threading.Thread(target=work, args=(n,)) for n in range(threads)]
[x.start() for x in ts]; [x.join() for x in ts]; t = time.perf_counter() - t; times.sort()
print(f'{threads} потоков: {sent[0]} запросов, {sent[1]/1e6:.0f} МБ, ошибок {len(errors)}, {sent[0]/t:.0f} в секунду, медиана {times[len(times)//2]*1e3:.2f} мс, 99% {times[len(times)*99//100]*1e3:.1f} мс', errors[:3])
