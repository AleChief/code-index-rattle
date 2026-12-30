import random, socket, sys, threading, time
port = int(sys.argv[1]); threads = int(sys.argv[2]); count = int(sys.argv[3]); seed = int(sys.argv[4])
words = [b'GET ', b'POST ', b'/echo', b'/health', b'/events', b' HTTP/1.1', b' HTTP/1.0', b'\r\n', b'\r\n\r\n', b'\n', b'\r', b':', b' ', b'Content-Length: ', b'Transfer-Encoding: chunked\r\n', b'Expect: 100-continue\r\n', b'Connection: close\r\n', b'5', b'ffffffffffffffff', b'0', b'hello', b';', b'\0', b'\x7f', b'\xff', b'Host: a\r\n']
stat = {}; lock = threading.Lock()
def work(n):
    rnd = random.Random(seed * 1000 + n)
    for i in range(count):
        kind = rnd.randrange(3)
        if kind == 0: data = rnd.randbytes(rnd.randrange(3000))
        elif kind == 1: data = b''.join(rnd.choice(words) for _ in range(rnd.randrange(40)))
        else:
            data = bytearray(b'POST /echo HTTP/1.1\r\nHost: a\r\nContent-Length: 11\r\n\r\nhello worldGET /health HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n')
            for _ in range(rnd.randrange(1, 5)): data[rnd.randrange(len(data))] = rnd.randrange(256)
        s = socket.create_connection(('127.0.0.1', port), 10); s.settimeout(20); out = b''
        try:
            s.sendall(data)
            if rnd.randrange(4): s.shutdown(socket.SHUT_WR)
            else: s.close(); out = None
            while out is not None:
                x = s.recv(65536)
                if not x: break
                out += x
        except ConnectionError: out = out and out + b'!'
        except TimeoutError: out = b'HTTP/1.1 TIMEOUT'
        s.close()
        key = 'ушёл сам' if out is None else ' '.join(p[:3].decode('latin1') for p in out.split(b'HTTP/1.1 ')[1:4]) or 'молча'
        with lock: stat[key] = stat.get(key, 0) + 1
ts = [threading.Thread(target=work, args=(n,)) for n in range(threads)]; t = time.time(); [x.start() for x in ts]; [x.join() for x in ts]
print(sum(stat.values()), 'соединений за', round(time.time() - t, 1), 'с:', dict(sorted(stat.items(), key=lambda p: -p[1])[:12]))
