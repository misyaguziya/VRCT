// Tauri のふり (アプリを動かさずに橋を試す)。window.__report = vrct-contract の記録のとおりに答え、通知する
(() => {
    const { cases, answers, told } = window.__report;
    const callbacks = {};
    let last_id = 0, index = 0, channel, held, step = 0, open = false, busy = false;
    // 要求が着くまでの間 (setTimeout は、見えない画面では遅い)
    const a_while = () => new Promise((done) => { const c = new MessageChannel(); c.port1.onmessage = done; c.port2.postMessage(0); });
    // 本物と同じく、番号の順に届くとは限らない: 2 つずつ入れ替えて渡す
    const raw = (message) => {
        const item = { index: index++, message };
        if (!held) { held = item; queueMicrotask(flush); return; }
        const first = held; held = undefined;
        callbacks[channel](item); callbacks[channel](first);
    };
    const flush = () => { if (held) { const item = held; held = undefined; callbacks[channel](item); } };
    const start = told.slice(0, told.findIndex((m) => m.endpoint === "/run/initialization_complete") + 1);
    const rest = told.slice(start.length);
    // 次の n 件の通知。keyboard_state は、vrct-contract がケースの通知に数えないもの
    const pushes = (n) => { while (n > 0) { const m = rest.shift(); raw(m); if (m.endpoint !== "/run/keyboard_state") n--; } };
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    window.__TAURI_INTERNALS__ = {
        transformCallback(callback) { callbacks[++last_id] = callback; return last_id; },
        unregisterCallback(id) { delete callbacks[id]; },
        async invoke(command, args) {
            args = JSON.parse(JSON.stringify(args)); // 本物も JSON にして渡す
            if (command === "plugin:window|close") { window.__closed = true; return null; }
            if (command === "connect_backend") {
                channel = Number(args.channel.split(":")[1]);
                start.forEach(raw);
                return true;
            }
            if (command === "wait_for_backend") { await a_while(); open = true; return null; }
            if (command !== "backend_request") throw `unknown command ${command}`;
            if (!open) throw "the backend is not open";
            // 本物は並行する fetch で、続けて呼ぶと追い越しがある: 前のものが着く前に来たら誤り
            if (busy) throw "sent before the last one arrived";
            busy = true;
            try { this.receive(args); } finally { await a_while(); busy = false; }
            return null;
        },
        receive(args) {
            const { endpoint, data } = args.request;
            const answer = (status, result) => raw({ status, endpoint, result });
            if (["/run/feed_watchdog", "/run/shutdown"].includes(endpoint)) return answer(200, true);
            if (endpoint === "/run/open_without_models") return; // 返事は、記録の起動の部分にもうある
            // 届いた要求が、記録のケースと同じ順、同じ値かを見る
            const [want, a] = [cases[step], answers[step]]; step++;
            const value = want.raw_data != null ? {} : want.data ?? undefined;
            if (endpoint !== want.endpoint || !same(data, value)) return answer(599, `expected ${want.name}, got ${endpoint} ${JSON.stringify(data)}`);
            pushes(a.push_results.length);
            answer(a.status, a.result);
            if (step === cases.length) rest.splice(0).forEach(raw);
        },
    };
})();
