// The screen's words in VRCT's five languages (en, ja, ko, zh-Hans, zh-Hant)
export const LANGUAGES = { en: "English", ja: "日本語", ko: "한국어", "zh-Hans": "简体中文", "zh-Hant": "繁體中文" };

const words = {
    en: {
        start: "Start", stop: "Stop", running: "Running", stopped: "Stopped", listening: "Listening on",
        lan: "Allow connections from the LAN (off: this PC only)",
        lan_note: "Use it only on a trusted network such as at home: the connection is not encrypted.",
        port: "Port", apply: "Apply",
        transcription: "Transcription", translation: "Translation", off: "Off", model: "Model", language: "Language",
        download: "Download", cancel: "Cancel",
        state_off: "Off", state_stopped: "The server is stopped", state_starting: "Starting…",
        state_missing: "Choose the model and press Download", state_ready: "Ready", state_failed: "Failed",
        dl_not_downloaded: "Not downloaded", dl_downloading: "Downloading {p}%", dl_downloaded: "Downloaded",
        dl_failed: "Download failed ({r})",
        device: "Processor", gpu: "GPU (auto)", cpu: "CPU",
        device_note: "If you play VRChat on this PC, CPU leaves the GPU to VRChat.",
        values: "Values to enter in VRCT", asr_url: "Transcription (Custom) URL", mt_url: "Translation (OpenAI Compatible) URL",
        api_key: "API key", show: "Show", hide: "Hide", copy: "Copy", copied: "Copied", regenerate: "Regenerate",
        regen_confirm: "Make a new API key? VRCT needs the new key entered again.",
        model_names: "Model names (choose them from the list in VRCT)",
        lan_off_url: "LAN is off: only VRCT on this PC can connect (http://127.0.0.1:{port}).",
        log: "Log", tray_show: "Show", tray_quit: "Quit",
    },
    ja: {
        start: "起動", stop: "停止", running: "稼働中", stopped: "停止中", listening: "待ち受け",
        lan: "LAN からの接続を許可する（OFF のときはこの PC からだけ）",
        lan_note: "通信は暗号化されません。自宅など信頼できるネットワークだけで使ってください。",
        port: "ポート", apply: "適用",
        transcription: "文字起こし", translation: "翻訳", off: "OFF", model: "モデル", language: "言語",
        download: "ダウンロード", cancel: "中止",
        state_off: "OFF", state_stopped: "サーバーは停止中", state_starting: "準備中…",
        state_missing: "モデルを選んでダウンロードしてください", state_ready: "準備完了", state_failed: "失敗",
        dl_not_downloaded: "未取得", dl_downloading: "ダウンロード中 {p}%", dl_downloaded: "取得済み",
        dl_failed: "ダウンロードに失敗しました（{r}）",
        device: "処理装置", gpu: "GPU（自動）", cpu: "CPU",
        device_note: "この PC で VRChat を遊ぶ場合は、CPU にすると GPU を VRChat に残せます。",
        values: "VRCT に入れる値", asr_url: "文字起こし (Custom) の URL", mt_url: "翻訳 (OpenAI Compatible) の URL",
        api_key: "API キー", show: "表示", hide: "隠す", copy: "コピー", copied: "コピーしました", regenerate: "作り直す",
        regen_confirm: "API キーを作り直しますか？ VRCT に新しいキーを入れ直す必要があります。",
        model_names: "モデル名（VRCT では一覧から選びます）",
        lan_off_url: "LAN は OFF です。この PC の VRCT からだけ接続できます（http://127.0.0.1:{port}）。",
        log: "ログ", tray_show: "表示", tray_quit: "終了",
    },
    ko: {
        start: "시작", stop: "정지", running: "실행 중", stopped: "정지됨", listening: "수신 주소",
        lan: "LAN에서의 연결 허용 (끄면 이 PC에서만)",
        lan_note: "통신은 암호화되지 않습니다. 집 등 신뢰할 수 있는 네트워크에서만 사용하세요.",
        port: "포트", apply: "적용",
        transcription: "음성 인식", translation: "번역", off: "끔", model: "모델", language: "언어",
        download: "다운로드", cancel: "중지",
        state_off: "끔", state_stopped: "서버가 정지되어 있습니다", state_starting: "준비 중…",
        state_missing: "모델을 선택하고 다운로드하세요", state_ready: "준비 완료", state_failed: "실패",
        dl_not_downloaded: "다운로드 안 됨", dl_downloading: "다운로드 중 {p}%", dl_downloaded: "다운로드됨",
        dl_failed: "다운로드 실패 ({r})",
        device: "처리 장치", gpu: "GPU (자동)", cpu: "CPU",
        device_note: "이 PC에서 VRChat을 한다면 CPU를 선택하면 GPU를 VRChat에 남길 수 있습니다.",
        values: "VRCT에 입력할 값", asr_url: "음성 인식 (Custom) URL", mt_url: "번역 (OpenAI Compatible) URL",
        api_key: "API 키", show: "표시", hide: "숨기기", copy: "복사", copied: "복사했습니다", regenerate: "다시 만들기",
        regen_confirm: "API 키를 다시 만들까요? VRCT에 새 키를 다시 입력해야 합니다.",
        model_names: "모델 이름 (VRCT에서는 목록에서 선택합니다)",
        lan_off_url: "LAN이 꺼져 있습니다. 이 PC의 VRCT에서만 연결할 수 있습니다 (http://127.0.0.1:{port}).",
        log: "로그", tray_show: "표시", tray_quit: "종료",
    },
    "zh-Hans": {
        start: "启动", stop: "停止", running: "运行中", stopped: "已停止", listening: "监听地址",
        lan: "允许来自局域网的连接（关闭时仅限本机）",
        lan_note: "通信未加密。请仅在家庭等可信网络中使用。",
        port: "端口", apply: "应用",
        transcription: "语音识别", translation: "翻译", off: "关闭", model: "模型", language: "语言",
        download: "下载", cancel: "取消",
        state_off: "关闭", state_stopped: "服务器已停止", state_starting: "准备中…",
        state_missing: "请选择模型并下载", state_ready: "就绪", state_failed: "失败",
        dl_not_downloaded: "未下载", dl_downloading: "下载中 {p}%", dl_downloaded: "已下载",
        dl_failed: "下载失败（{r}）",
        device: "处理器", gpu: "GPU（自动）", cpu: "CPU",
        device_note: "如果在本机玩 VRChat，选择 CPU 可以把 GPU 留给 VRChat。",
        values: "填入 VRCT 的值", asr_url: "语音识别 (Custom) URL", mt_url: "翻译 (OpenAI Compatible) URL",
        api_key: "API 密钥", show: "显示", hide: "隐藏", copy: "复制", copied: "已复制", regenerate: "重新生成",
        regen_confirm: "重新生成 API 密钥？需要在 VRCT 中重新输入新密钥。",
        model_names: "模型名称（在 VRCT 中从列表选择）",
        lan_off_url: "局域网已关闭：仅本机的 VRCT 可以连接（http://127.0.0.1:{port}）。",
        log: "日志", tray_show: "显示", tray_quit: "退出",
    },
    "zh-Hant": {
        start: "啟動", stop: "停止", running: "執行中", stopped: "已停止", listening: "監聽位址",
        lan: "允許來自區域網路的連線（關閉時僅限本機）",
        lan_note: "通訊未加密。請僅在家中等可信任的網路中使用。",
        port: "連接埠", apply: "套用",
        transcription: "語音辨識", translation: "翻譯", off: "關閉", model: "模型", language: "語言",
        download: "下載", cancel: "取消",
        state_off: "關閉", state_stopped: "伺服器已停止", state_starting: "準備中…",
        state_missing: "請選擇模型並下載", state_ready: "就緒", state_failed: "失敗",
        dl_not_downloaded: "未下載", dl_downloading: "下載中 {p}%", dl_downloaded: "已下載",
        dl_failed: "下載失敗（{r}）",
        device: "處理器", gpu: "GPU（自動）", cpu: "CPU",
        device_note: "如果在本機玩 VRChat，選擇 CPU 可以把 GPU 留給 VRChat。",
        values: "填入 VRCT 的值", asr_url: "語音辨識 (Custom) URL", mt_url: "翻譯 (OpenAI Compatible) URL",
        api_key: "API 金鑰", show: "顯示", hide: "隱藏", copy: "複製", copied: "已複製", regenerate: "重新產生",
        regen_confirm: "重新產生 API 金鑰？需要在 VRCT 中重新輸入新金鑰。",
        model_names: "模型名稱（在 VRCT 中從清單選擇）",
        lan_off_url: "區域網路已關閉：僅本機的 VRCT 可以連線（http://127.0.0.1:{port}）。",
        log: "日誌", tray_show: "顯示", tray_quit: "結束",
    },
};

export function initialLanguage() {
    const saved = localStorage.getItem("language");
    if (saved && words[saved]) return saved;
    const n = (navigator.language || "en").toLowerCase();
    if (n.startsWith("ja")) return "ja";
    if (n.startsWith("ko")) return "ko";
    if (n.startsWith("zh")) return n.includes("tw") || n.includes("hk") || n.includes("hant") ? "zh-Hant" : "zh-Hans";
    return "en";
}

export function translator(language) {
    return (key, values = {}) => (words[language][key] ?? words.en[key] ?? key).replace(/\{(\w+)\}/g, (_, k) => values[k] ?? "");
}
