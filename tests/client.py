"""Client HTTP minimal pour les essais : cookies, sans suivre les redirections tout seul."""
import http.cookiejar, json, urllib.error, urllib.parse, urllib.request


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a):
        return None


class Client:
    def __init__(self, base=""):
        self.base = base.rstrip("/")
        self.jar = http.cookiejar.CookieJar()
        self.http = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect(), urllib.request.HTTPCookieProcessor(self.jar))

    def raw(self, method, url, body=None, headers=None):
        req = urllib.request.Request(urllib.parse.urljoin(self.base + "/", url), body, headers or {}, method=method)
        try:
            r = self.http.open(req, timeout=40)
        except urllib.error.HTTPError as e:
            r = e
        return r.status, r.headers, r.read()

    def json(self, method, url, body=None):
        data = None if body is None else json.dumps(body).encode()
        code, _, out = self.raw(method, url, data, {"Content-Type": "application/json"} if data else {})
        try:
            return code, json.loads(out)
        except ValueError:
            return code, out


count = 0


def check(label, ok, detail=""):
    global count
    if not ok:
        raise SystemExit(f"ECHEC  {label}  {detail}")
    count += 1
    print(f"ok     {label}")
