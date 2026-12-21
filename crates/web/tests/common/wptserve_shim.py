# WPT の .py ハンドラーを、wptserve の request / response の一部をまねて動かす（examples/wpt.rs から使う）
# 1 行に 1 つの JSON のリクエストを stdin で受け、1 行の JSON の応答を stdout に返す。
# time.sleep は実際には待たず、仮想時間として応答の各部分の時刻に足す。
import base64
import importlib.util
import json
import sys
import threading
import time
import types
from urllib.parse import parse_qsl, urlsplit


def isomorphic_decode(s):
    if isinstance(s, str):
        return s
    if isinstance(s, bytes):
        return s.decode("iso-8859-1")
    raise TypeError("Unexpected value (expecting string-like): %r" % s)


def isomorphic_encode(s):
    if isinstance(s, bytes):
        return s
    if isinstance(s, str):
        return s.encode("iso-8859-1")
    if isinstance(s, int):
        return str(s).encode("iso-8859-1")
    raise TypeError("Unexpected value (expecting string-like): %r" % s)


def json_handler(func):
    def inner(request, response, *args, **kwargs):
        value = func(request, response, *args, **kwargs)
        response.headers.set(b"Content-Type", b"application/json")
        return json.dumps(value)
    return inner


# wptserve.utils / wptserve.handlers の代わり
_w = types.ModuleType("wptserve")
_u = types.ModuleType("wptserve.utils")
_u.isomorphic_decode = isomorphic_decode
_u.isomorphic_encode = isomorphic_encode
_h = types.ModuleType("wptserve.handlers")
_h.json_handler = json_handler
_w.utils = _u
_w.handlers = _h
sys.modules["wptserve"] = _w
sys.modules["wptserve.utils"] = _u
sys.modules["wptserve.handlers"] = _h

_clock = [0.0]


def _sleep(secs):
    _clock[0] += float(secs) * 1000.0


time.sleep = _sleep


class MultiDict(dict):
    def __setitem__(self, name, value):
        dict.__setitem__(self, name, [value])

    def add(self, name, value):
        if name in self:
            dict.__getitem__(self, name).append(value)
        else:
            dict.__setitem__(self, name, [value])

    def __getitem__(self, key):
        return self.first(key)

    def first(self, key, default=KeyError):
        if key in self and dict.__getitem__(self, key):
            return dict.__getitem__(self, key)[0]
        if default is KeyError:
            raise KeyError(key)
        return default

    def last(self, key, default=KeyError):
        if key in self and dict.__getitem__(self, key):
            return dict.__getitem__(self, key)[-1]
        if default is KeyError:
            raise KeyError(key)
        return default

    def get(self, key, default=None):
        return self.first(key, default)

    def get_list(self, key):
        return dict.__getitem__(self, key) if key in self else []


class RequestHeaders(dict):
    def __init__(self, pairs):
        for k, v in pairs:
            k = isomorphic_encode(k).lower()
            v = isomorphic_encode(v)
            if dict.__contains__(self, k):
                dict.__getitem__(self, k).append(v)
            else:
                dict.__setitem__(self, k, [v])

    def __getitem__(self, key):
        values = dict.__getitem__(self, isomorphic_encode(key).lower())
        return values[0] if len(values) == 1 else b", ".join(values)

    def __contains__(self, key):
        return dict.__contains__(self, isomorphic_encode(key).lower())

    def get(self, key, default=None):
        try:
            return self[key]
        except KeyError:
            return default

    def get_list(self, key, default=None):
        try:
            return dict.__getitem__(self, isomorphic_encode(key).lower())
        except KeyError:
            return default if default is not None else []

    def items(self):
        return [(k, self[k]) for k in self]

    def iteritems(self):
        return iter(self.items())


class Stash(object):
    """wptserve と同じく、path を省くとリクエストの URL のパスで分ける"""

    def __init__(self, data, default_path):
        self.data = data
        self.default_path = default_path
        self.lock = threading.Lock()

    def _key(self, key, path):
        path = isomorphic_decode(path) if path else self.default_path
        return (path, isomorphic_decode(key) if isinstance(key, bytes) else str(key))

    def put(self, key, value, path=None):
        k = self._key(key, path)
        if k in self.data:
            raise ValueError("duplicate stash key")
        self.data[k] = value

    def take(self, key, path=None):
        return self.data.pop(self._key(key, path), None)


class Server(object):
    def __init__(self, data, path):
        self.stash = Stash(data, path)
        self.config = {}


class Cookie(object):
    def __init__(self, name, value):
        self.key = name
        self.value = value


class Auth(object):
    def __init__(self, headers):
        self.username = None
        self.password = None
        v = headers.get(b"authorization")
        if v and v[:6].lower() == b"basic ":
            try:
                d = base64.b64decode(v[6:].strip())
                self.username, _, self.password = d.partition(b":")
            except Exception:
                pass


class UrlParts(object):
    def __init__(self, url):
        p = urlsplit(url)
        self.scheme = p.scheme
        self.netloc = p.netloc
        self.path = p.path
        self.query = p.query
        self.fragment = p.fragment
        self.hostname = p.hostname
        self.port = p.port


class Request(object):
    def __init__(self, stash, j):
        self.method = j["method"]
        self.url = j["url"]
        self.url_parts = UrlParts(self.url)
        self.server = Server(stash, self.url_parts.path)
        self.request_path = self.url_parts.path + ("?" + self.url_parts.query if self.url_parts.query else "")
        self.raw_headers = RequestHeaders(j["headers"])
        self.headers = self.raw_headers
        self.body = base64.b64decode(j["body"])
        self.GET = MultiDict()
        for k, v in parse_qsl(self.url_parts.query, keep_blank_values=True, encoding="iso-8859-1"):
            self.GET.add(isomorphic_encode(k), isomorphic_encode(v))
        self.POST = MultiDict()
        ct = self.headers.get(b"content-type", b"") or b""
        if ct.startswith(b"application/x-www-form-urlencoded"):
            for k, v in parse_qsl(isomorphic_decode(self.body), keep_blank_values=True, encoding="iso-8859-1"):
                self.POST.add(isomorphic_encode(k), isomorphic_encode(v))
        self.cookies = MultiDict()
        for part in (self.headers.get(b"cookie", b"") or b"").split(b";"):
            if b"=" in part:
                n, _, v = part.strip().partition(b"=")
                self.cookies.add(n, Cookie(n, v))
        self.auth = Auth(self.headers)


class ResponseHeaders(object):
    def __init__(self):
        self.list = []

    def set(self, name, value):
        n = isomorphic_encode(name)
        self.list = [p for p in self.list if p[0].lower() != n.lower()]
        self.list.append((n, isomorphic_encode(value)))

    def append(self, name, value):
        self.list.append((isomorphic_encode(name), isomorphic_encode(value)))

    def update(self, items):
        for n, v in (items.items() if isinstance(items, dict) else items):
            self.set(n, v)

    def get(self, name, default=None):
        n = isomorphic_encode(name).lower()
        for k, v in self.list:
            if k.lower() == n:
                return v
        return default

    def __contains__(self, name):
        return self.get(name) is not None


class Writer(object):
    def __init__(self, resp):
        self.resp = resp

    def write_status(self, code=None, message=None):
        if code is not None:
            self.resp.status = (code, message) if message is not None else code

    def write_header(self, name, value):
        self.resp.headers.append(name, value)

    def end_headers(self):
        self.resp._send_head()

    def write_content(self, data):
        self.resp._send_head()
        if isinstance(data, str):
            data = data.encode("utf-8")
        self.resp._chunks.append((_clock[0], data))

    def write(self, data):
        self.write_content(data)

    def write_data(self, data, last=False):
        self.write_content(data)

    def flush(self):
        pass


class Response(object):
    def __init__(self):
        self.status = 200
        self.headers = ResponseHeaders()
        self.content = None
        self.writer = Writer(self)
        self._head_t = None
        self._chunks = []

    @property
    def status_code(self):
        return self.status[0] if isinstance(self.status, tuple) else self.status

    def _send_head(self):
        if self._head_t is None:
            self._head_t = _clock[0]

    def write_status_headers(self):
        self._send_head()

    def add_required_headers(self):
        pass

    def close_connection(self, *a):
        pass

    def set_error(self, code, message=u""):
        self.status = code
        self.content = message

    def set_cookie(self, name, value, path=b"/", domain=None, max_age=None, expires=None, samesite=None, secure=False, httponly=False, comment=None):
        v = isomorphic_encode(name) + b"=" + isomorphic_encode(value)
        if path:
            v += b"; Path=" + isomorphic_encode(path)
        if domain:
            v += b"; Domain=" + isomorphic_encode(domain)
        if max_age is not None:
            v += b"; Max-Age=" + isomorphic_encode(str(int(max_age.total_seconds()) if hasattr(max_age, "total_seconds") else max_age))
        if samesite:
            v += b"; SameSite=" + isomorphic_encode(samesite)
        if secure:
            v += b"; Secure"
        if httponly:
            v += b"; HttpOnly"
        self.headers.append(b"Set-Cookie", v)

    def delete_cookie(self, name, path=b"/", domain=None):
        self.set_cookie(name, b"", path=path, domain=domain, max_age=0)


_modules = {}


def load(path):
    m = _modules.get(path)
    if m is None:
        spec = importlib.util.spec_from_file_location("handler_%d" % len(_modules), path)
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        _modules[path] = m
    return m


def body_bytes(v):
    if v is None:
        return b""
    if isinstance(v, bytes):
        return v
    if isinstance(v, str):
        return v.encode("utf-8")
    if isinstance(v, (list, tuple)):
        return b"".join(body_bytes(x) for x in v)
    return isomorphic_encode(v)


def run(server, j):
    _clock[0] = 0.0
    req = Request(server, j)
    resp = Response()
    rv = load(j["file"]).main(req, resp)
    if rv is not None:
        if isinstance(rv, tuple):
            if len(rv) == 3:
                resp.status, hs, resp.content = rv
            elif len(rv) == 2:
                hs, resp.content = rv
            else:
                raise ValueError("bad return")
            for n, v in hs:
                resp.headers.append(n, v)
        else:
            resp.content = rv
    if resp.content is not None:
        resp._send_head()
        resp._chunks.append((_clock[0], body_bytes(resp.content)))
    resp._send_head()
    st = resp.status
    if isinstance(st, tuple):
        code, text = st
    else:
        code, text = st, None
    if text is None:
        text = {200: "OK", 204: "No Content", 301: "Moved Permanently", 302: "Found", 303: "See Other", 307: "Temporary Redirect", 308: "Permanent Redirect", 400: "Bad Request", 401: "Unauthorized", 404: "Not Found", 500: "Internal Server Error"}.get(int(code), "")
    return {
        "status": int(code),
        "text": isomorphic_decode(text),
        "headers": [[isomorphic_decode(k), isomorphic_decode(v)] for k, v in resp.headers.list],
        "head_t": resp._head_t,
        "chunks": [[t, base64.b64encode(b).decode("ascii")] for t, b in resp._chunks if b],
    }


def main():
    server = {}
    for line in sys.stdin:
        try:
            out = run(server, json.loads(line))
        except Exception as e:
            import traceback
            msg = traceback.format_exc()
            out = {"status": 500, "text": "Internal Server Error", "headers": [["Content-Type", "text/plain"]], "head_t": 0, "chunks": [[0, base64.b64encode(msg.encode("utf-8")).decode("ascii")]], "error": msg}
        sys.stdout.write(json.dumps(out) + "\n")
        sys.stdout.flush()


main()
