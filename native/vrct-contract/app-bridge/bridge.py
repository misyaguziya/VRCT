"""vrct-contract と、バックエンドが中で動く VRCT.exe をつなぐ橋。

  python bridge.py prepare <VRCT.exe のフォルダー> <新しいフォルダー>   VRCT.exe と _internal を写し、bridge.cmd を置く
  vrct-contract run --exe <新しいフォルダー>\\bridge.cmd --name app --out app.json [--config <config.json>]
  vrct-contract compare before.json app.json --pushes --screen

bridge.cmd は sidecar と同じ行を stdin から受け、stdout に返す。その間は、見えないデスクトップの VRCT.exe の画面の中で、
画面と同じ Tauri コマンド (connect_backend、wait_for_backend、backend_request) と Channel を使う (page.js)。VRCT の画面は動かさない。
stdin が終わると窓を閉じ、VRCT.exe と子のプロセスが消えるまでを bridge.json に書く。

設定、記録、WebView2 のデータはフォルダーの中だけ、通信は死んだ代理サーバーへ。VRChat か SteamVR が動いている間は始めず、
途中で始まったら止める。

確かめるための環境変数:
  BRIDGE_FAKE=<記録.json>             VRCT.exe の代わりに、その記録のとおりに答える相手 (Edge、画面なし) を使う
  BRIDGE_BREAK=answer|push|order     返事を 1 つ変える、通知を 1 つ落とす、同じ名前の通知 2 つを入れ替える (照合が失敗すること)

要るもの: Windows、Python 3.11、pywin32、psutil、websocket-client、npm install 済みのリポジトリー。
"""
import base64, http.server, json, os, shutil, socket, subprocess, sys, threading, time, urllib.request
from pathlib import Path

import psutil, websocket, win32con, win32event, win32job, win32process, win32service

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
OWNER_APPS = {"vrchat.exe", "vrserver.exe"}
DEAD_PROXY = "http://127.0.0.1:9"  # vrct-contract の offline と同じ


def owner_apps():
    return sorted({n for p in psutil.process_iter(["name"]) if (n := (p.info["name"] or "").lower()) in OWNER_APPS})


def free_port():
    with socket.create_server(("127.0.0.1", 0)) as s:
        return s.getsockname()[1]


def page_script():
    """page.js と @tauri-apps/api を 1 つにしたもの"""
    esbuild = REPO / "node_modules" / "esbuild" / "bin" / "esbuild"
    return subprocess.run(["node", str(esbuild), str(HERE / "page.js"), "--bundle", "--format=iife"],
                          cwd=REPO, check=True, capture_output=True, encoding="utf-8").stdout


class App:
    """見えないデスクトップの VRCT.exe (か Edge) 1 つ。子もすべて Job に入り、このプロセスが終われば消える"""

    def __init__(self, exe, args="", env=None, folder=None):
        self.folder = Path(folder or Path(exe).parent)
        self.port = free_port()
        self.desktop = win32service.CreateDesktop("VRCTContract", 0, win32con.GENERIC_ALL, None)
        self.job = win32job.CreateJobObject(None, "")
        limits = win32job.QueryInformationJobObject(self.job, win32job.JobObjectExtendedLimitInformation)
        limits["BasicLimitInformation"]["LimitFlags"] = win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        win32job.SetInformationJobObject(self.job, win32job.JobObjectExtendedLimitInformation, limits)
        environ = {k: v for k, v in os.environ.items() if not k.upper().startswith(("VRCT_", "BRIDGE_"))}
        environ |= {"HTTP_PROXY": DEAD_PROXY, "HTTPS_PROXY": DEAD_PROXY, "ALL_PROXY": DEAD_PROXY, "NO_PROXY": "",
                    "WEBVIEW2_USER_DATA_FOLDER": str(self.folder / "_webview2"),
                    "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={self.port} --proxy-server={DEAD_PROXY}",
                    **(env or {})}
        startup = win32process.STARTUPINFO()
        startup.lpDesktop = "WinSta0\\VRCTContract"
        command = f'"{exe}" {args.format(port=self.port)}'
        self.process, thread, self.pid, _ = win32process.CreateProcess(
            str(exe), command, None, None, False, win32con.CREATE_SUSPENDED | win32con.CREATE_UNICODE_ENVIRONMENT,
            environ, str(self.folder), startup)
        win32job.AssignProcessToJobObject(self.job, self.process)
        win32process.ResumeThread(thread)

    def names(self):
        """まだ残っているプロセス {名前: 数}"""
        out = {}
        for pid in win32job.QueryInformationJobObject(self.job, win32job.JobObjectBasicProcessIdList):
            try:
                name = psutil.Process(pid).name()
                out[name] = out.get(name, 0) + 1
            except psutil.NoSuchProcess:
                pass
        return out

    def gone(self, ms=0):
        return win32event.WaitForSingleObject(self.process, ms) == win32event.WAIT_OBJECT_0

    def wait_gone(self, since, limit=30):
        """VRCT.exe と、すべてのプロセスが消えるまで (since から、ミリ秒)。残ったものは止める"""
        end, out = since + limit, {"exe_ms": None, "all_ms": None}
        while time.perf_counter() < end:
            if out["exe_ms"] is None and self.gone():
                out["exe_ms"] = round((time.perf_counter() - since) * 1000)
            if not self.names():
                out["all_ms"] = round((time.perf_counter() - since) * 1000)
                break
            time.sleep(0.01)
        out["left"] = self.names()
        out["exit_code"] = win32process.GetExitCodeProcess(self.process) if self.gone() else None
        self.kill()
        return out

    def kill(self):
        win32job.TerminateJobObject(self.job, 1)

    def page(self, timeout=60):
        """メイン画面の DevTools の口。まだ何も読み込んでいないときに見つけるため、続けて見る"""
        opener, end = urllib.request.build_opener(urllib.request.ProxyHandler({})), time.time() + timeout
        while time.time() < end and not self.gone():
            try:
                socket.create_connection(("127.0.0.1", self.port), timeout=0.05).close()
                pages = json.load(opener.open(f"http://127.0.0.1:{self.port}/json/list", timeout=0.5))
                for page in pages:
                    if page["type"] == "page" and "vr.html" not in page["url"]:
                        return Page(page["webSocketDebuggerUrl"])
            except (OSError, ValueError):
                pass
            time.sleep(0.005)
        raise RuntimeError("the page did not open")


class Page:
    """DevTools の 1 本のつなぎ。届いたものは 1 つのスレッドが読む"""

    def __init__(self, url):
        self.ws = websocket.create_connection(url, timeout=60, suppress_origin=True)
        self.ws.settimeout(None)
        self.lock, self.last, self.waiting = threading.Lock(), 0, {}
        self.told = lambda kind, value: None
        self.closed = threading.Event()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        try:
            while True:
                m = json.loads(self.ws.recv())
                if m.get("method") == "Runtime.bindingCalled":
                    self.told(*json.loads(m["params"]["payload"]))
                elif (box := self.waiting.pop(m.get("id"), None)) is not None:
                    box.append(m)
                    box[0].set()
        except Exception:
            pass
        self.closed.set()
        for box in list(self.waiting.values()):
            box[0].set()

    def post(self, method, **params):
        with self.lock:
            self.last += 1
            self.waiting[self.last] = box = [threading.Event()]
            self.ws.send(json.dumps({"id": self.last, "method": method, "params": params}))
        return box

    def call(self, method, timeout=60, **params):
        box = self.post(method, **params)
        box[0].wait(timeout)
        if len(box) < 2:
            raise RuntimeError(f"no answer to {method}")
        if "error" in box[1]:
            raise RuntimeError(box[1]["error"])
        return box[1]["result"]

    def js(self, code, timeout=60):
        r = self.call("Runtime.evaluate", timeout, expression=code, returnByValue=True, awaitPromise=True)
        if "exceptionDetails" in r:
            raise RuntimeError(r["exceptionDetails"].get("exception", {}).get("description") or r["exceptionDetails"])
        return r["result"].get("value")

    def take_over(self, script):
        """script を、画面の文書の始まりに入れる。画面がもう始まっていたら失敗 (流し直す)"""
        self.call("Page.enable")
        self.call("Runtime.enable")
        self.call("Runtime.addBinding", name="__toBridge")
        self.call("Page.addScriptToEvaluateOnNewDocument", source=script)

    def wait_bridge(self, timeout=60):
        end = time.time() + timeout
        while time.time() < end:
            state = self.js("location.hostname !== 'tauri.localhost' ? '' : window.__bridge && window.__TAURI_INTERNALS__ ? 'bridge' : 'late'")
            if state == "late":
                time.sleep(0.2)
                if not self.js("!!(window.__bridge && window.__TAURI_INTERNALS__)"):
                    raise RuntimeError("too late: VRCT's own page had started. Run again")
            elif state == "bridge":
                return
            time.sleep(0.01)
        raise RuntimeError("the page did not load")


# ------------------------------------------------------------------------------------ 偽の相手

def fake(report):
    """画面なしの Edge と、読み込まれたら照合を乱す「画面」。戻り値: App と、Page を用意する関数"""
    class Site(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            js = self.path.endswith(".js")
            body = (b"window.__TAURI_INTERNALS__.invoke('backend_request', {request: {endpoint: '/the/page/ran'}});" if js
                    else b"<!doctype html><div id=root></div><script type=module src=/ui.js></script>")
            self.send_response(200)
            self.send_header("Content-Type", "text/javascript" if js else "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        def log_message(self, *_): pass

    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    site.handle_error = lambda *_: None  # 橋が画面の読み込みを止めた
    threading.Thread(target=site.serve_forever, daemon=True).start()
    edge = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft/Edge/Application/msedge.exe"
    data = Path.cwd() / "_webview2"
    app = App(edge, f'--headless=new --disable-gpu --no-first-run --no-proxy-server --disable-background-networking --disable-features=msSmartScreenProtection --remote-debugging-port={{port}} --user-data-dir="{data}" about:blank', folder=Path.cwd())

    def ready(page, script):
        recorded = Path(report).read_text(encoding="utf-8")
        page.take_over(f"window.__report = {recorded};" + (HERE / "fake.js").read_text(encoding="utf-8") + script)
        page.post("Page.navigate", url=f"http://tauri.localhost:{site.server_port}/")
    return app, ready


# ------------------------------------------------------------------------------------------- 橋

class Breaker:
    """わざと 1 か所だけ壊す (BRIDGE_BREAK)。起動が終わってから"""

    def __init__(self, how):
        assert how in (None, "answer", "push", "order"), how
        self.how, self.started, self.held = how, False, None

    def __call__(self, m):
        name = m["endpoint"]
        if not self.started:
            self.started = name == "/run/initialization_complete"
        elif self.how == "answer" and name == "/get/data/transparency":  # 値まで比べるケース
            self.how = None
            return [{**m, "result": m["result"] + 1}]
        elif name == "/run/transcription_routes":  # 毎回ほぼ中身が違う
            if self.how == "push":
                self.how = None
                return []
            if self.how == "order":  # 次に届く、同じ名前で中身の違うものと入れ替える
                if self.held is None:
                    self.held = m
                    return []
                if m != self.held:
                    self.how = None
                    return [m, self.held]
        return [m]


def serve():
    folder, report = Path.cwd(), os.environ.get("BRIDGE_FAKE")
    if not report and (running := owner_apps()):
        sys.exit(f"not started: {', '.join(running)} is running")
    script = page_script()
    out, lock, breaker = sys.stdout.buffer, threading.Lock(), Breaker(os.environ.get("BRIDGE_BREAK"))

    def told(kind, value):
        if kind == "error":
            print(value, file=sys.stderr, flush=True)
            return
        with lock:
            for message in breaker(value):
                out.write(json.dumps(message).encode() + b"\n")
            out.flush()

    if report:
        app, ready = fake(report)
    else:
        app, ready = App(folder / "VRCT.exe"), Page.take_over

    def watch():
        while not report:
            if running := owner_apps():
                app.kill()
                print(f"stopped: {', '.join(running)} started", file=sys.stderr, flush=True)
                os._exit(3)
            time.sleep(1)
    threading.Thread(target=watch, daemon=True).start()

    result = {"fake": bool(report)}
    try:
        page = app.page()
        ready(page, script)
        page.wait_bridge()
        page.told = told
        result["scripts_of_the_page"] = page.js("window.__bridge.connect()", 300)
        if result["scripts_of_the_page"]:
            raise RuntimeError("VRCT's own page was read")
        for line in sys.stdin.buffer:
            request = json.loads(line)
            if (data := request.pop("data", None)) is not None:
                try:
                    request["data"] = json.loads(base64.b64decode(data, validate=True))
                except ValueError:
                    request["data"] = {}  # sidecar の stdin と同じ
            page.post("Runtime.evaluate", expression=f"window.__bridge.send([{json.dumps(request)}])")
        since = time.perf_counter()
        page.post("Runtime.evaluate", expression="window.__bridge.close()")
        if report:
            result["closed"] = page.js("window.__closed === true")
            page.post("Browser.close")
        result |= app.wait_gone(since)
    except Exception as error:
        result["error"] = repr(error)
        print(f"bridge: {error!r}", file=sys.stderr, flush=True)
    finally:
        app.kill()
        (folder / "bridge.json").write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    os._exit(1 if "error" in result else 0)


def prepare(source, target):
    source, target = Path(source).resolve(), Path(target).resolve()
    target.mkdir(parents=True)
    shutil.copy2(source / "VRCT.exe", target)
    shutil.copytree(source / "_internal", target / "_internal")
    write_cmd(target)


def write_cmd(target):
    (target / "bridge.cmd").write_text(f'@"{sys.executable}" -X utf8 "{HERE / "bridge.py"}" serve\r\n', encoding="utf-8")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["prepare", source, target]:
            prepare(source, target)
        case ["serve"]:
            serve()
        case _:
            sys.exit(__doc__)
