# P5 文字起こしの評価: speech.cpp v0.15.0 / Cohere Transcribe (2026-12-09)

`docs/p5_engine_eval_vrchat_2026-12-01.md` と同じ FLEURS、NFKC・小文字化・句読点除去の正規化で比較する。日本語・韓国語・中国語は CER、英語は WER。

## 条件

- GPU: RTX 2080 Ti (11 GB)、speech.cpp v0.15.0 Vulkan。VRChat と SteamVR は計測開始時から稼働中。開始時の全体 VRAM 使用量は 7,304 MiB、GPU 使用率は 23%。これらを含め、所有者のプロセスは終了していない。
- CPU: Intel Core i7-9700K (8 コア / 8 スレッド)。speech.cpp の CPU 実測は `--threads 4`。
- `nvidia-smi` の全体 VRAM を 250 ms ごとに採取。下記のピークには VRChat・SteamVR など他プロセスの使用量も含む。
- 音声: FLEURS test の ja/en/ko/zh 各 50 文、同じ共通 ID。quiet 判定は既存の silence/noise/tone に、合成した hum/click/breath を加え、正解テキストは空。
- speech.cpp は `serve <GGUF> --device gpu|cpu --threads 4`。各モデルを単独で起動し、`verbose_json` の `text` を評価。
- モデル: Whisper turbo int8、Haas-ja v1.0、Qwen3-ASR 1.7B、Cohere 2.0 Q8_0 / Q4_K、Cohere Nano Q8_0。

## v0.11.3 からの互換性

- v0.11.4 は日本語調整版と Nemotron Streaming、v0.12.0 は主に Haru 122B・install/docs、v0.13.0 は Cohere 2.0 / Nano、v0.14.0 は Cohere の flash attention と単語時刻、v0.15.0 は Irodori-TTS v5 を追加。
- `speech serve` は v0.11.3 と v0.15.0 で `MODEL`, `--port`, `--device`, `--threads` を受け付ける。`GET /health` は 200、`POST /v1/audio/transcriptions` の `file`, `language`, `response_format=verbose_json` と `text` 応答フィールドは維持されている。VRCT が読むのは `text` のみで、任意の応答フィールド追加は影響しない。
- VRCT 固有のサーバー状態 (`stopped/starting/ready/unavailable`) は子プロセスと `/health` を見て作るため、speech.cpp 内部の状態形式に依存しない。

## GPU

遅延は 1 発話あたりの p50/p90、VRAM は計測プロセスを含む GPU 全体の最大 MiB (開始時との差)。

| エンジン | ja CER (p50/p90 ms) | en WER (p50/p90 ms) | ko CER (p50/p90 ms) | zh CER (p50/p90 ms) | 最大 VRAM (MiB) | quiet で出た文字 |
|---|---:|---:|---:|---:|---:|---|
| Cohere Transcribe 2.0 Q8_0 | 1.7% (385 / 550) | 3.4% (448 / 1,985) | 3.3% (427 / 2,125) | 5.0% (505 / 2,123) | 9,634 (+2,949) | なし |
| Cohere Transcribe 2.0 Q4_K | 2.0% (444 / 636) | 3.6% (445 / 549) | 3.4% (446 / 2,030) | 5.3% (452 / 2,117) | 8,597 (+1,764) | なし |
| Cohere Transcribe 2.0 Nano Q8_0 | 3.2% (301 / 434) | 4.3% (228 / 336) | 3.9% (284 / 389) | 6.5% (310 / 490) | 7,841 (+1,028) | なし |
| Qwen3-ASR 1.7B Q8_0 | 4.8% (413 / 1,617) | 4.0% (387 / 1,501) | 3.8% (435 / 755) | 4.3% (309 / 413) | 10,105 (+3,066) | 6種類すべてで「はい。」 |
| Haas-ja v1.0 Q8_0 | 3.5% (83 / 211) | - | - | - | 7,511 (+806) | noise: 「うん。」 |
| Whisper turbo int8 (12/1参考) | 4.0% (433 / 600) | 4.8% (338 / 未計測) | 4.0% (390 / 未計測) | 5.7% (403 / 未計測) | 未計測 | 「ご視聴ありがとうございました」 |

`最大 VRAM` は `nvidia-smi` で採った GPU 全体のピークと起動直前からの増分。Whisper turbo は今回 CTranslate2 の CUDA 呼び出しが応答しなかったため、12/1 の既存記録を参考値として載せた。

### Whisper turbo int8 の再計測

今回 `eval_local.exe` で 50 文ずつの GPU 計測を始めたが、起動後10分待っても JSON ができず、`eval_local.exe` の CPU 使用時間も約2秒から進まなかった。5文ずつの再試行も約1分応答しなかったため、自分が開始した `eval_local.exe` と計測スクリプトだけを終了した。VRChat・SteamVR は動かしたまま。失敗した試行の入力 JSON は `D:\VRCT-PF-VRCT-08-eval-2026-12-09\results\gpu\whisper-turbo-gpu.in.json` と `D:\VRCT-PF-VRCT-08-eval-2026-12-09\results\gpu-smoke\whisper-turbo-gpu.in.json`。

## CPU (4 threads)

| エンジン | ja CER (p50/p90 ms) | en WER (p50/p90 ms) | ko CER (p50/p90 ms) | zh CER (p50/p90 ms) |
|---|---:|---:|---:|---:|
| Cohere Transcribe 2.0 Q8_0 | 1.7% (5,668 / 8,370) | 3.6% (3,999 / 7,642) | 3.3% (5,385 / 9,158) | 5.0% (5,063 / 7,355) |
| Cohere Transcribe 2.0 Nano Q8_0 | 3.2% (1,607 / 2,174) | 4.3% (1,161 / 2,209) | 3.7% (1,707 / 3,189) | 6.6% (1,517 / 2,767) |
| Haas-ja v1.0 Q8_0 | 3.6% (1,564 / 2,376) | - | - | - |

## 結果の判断

GPU の今回測定では Cohere 2.0 Q8_0 は Qwen3-ASR 1.7B より ja/en/ko の誤り率が低く、zh では0.7ポイント高い。前回の Whisper turbo int8 の参考値と比べると Cohere Q8_0 は4言語とも誤り率が低いが、Whisper の今回の再測定と en/ko/zh の p90 は未取得。Q8_0 は最大9.6 GBで実行でき、Qwen の10.1 GBより余裕があり、p50は日本語385 ms・英語448 ms・韓国語427 ms・中国語505 ms。長い発話では p90 が約2.0〜2.1秒まで伸びた。

Nano は Qwen より ja の CER が低い一方、en/ko/zh は高い。起動直前との差分で見た Nano の VRAM 増分は Qwen の約3分の1で、GPU では ja/en/ko の p50 が Qwen より短かった。Cohere Q8_0/Q4_K/Nano は silence/noise/tone/hum/click/breath で文字を出さず、Qwen は全6音声で「はい。」を出した。Haas-ja は noise だけに「うん。」を出した。既存の Haas-ja / Qwen3-ASR は v0.15.0 で全テスト音声の応答を返し、失敗は0件。

採用候補は Cohere 2.0 Q8_0。4言語すべてで前回 Whisper より誤り率が低く、Qwen より3言語で低く、quiet 音声にも反応しなかった。Nano は小型・高速だが中国語の誤り率が高く、全言語置き換えには向かない。Q4_K は Q8_0 より最大VRAMが約1.0 GB少ない代わりに、4言語すべてで誤り率が0.1〜0.3ポイント高い。

CPU 4スレッドでも Cohere Q8_0 の誤り率は GPU とほぼ同じで、en だけ 0.2 ポイント高かった。Nano も CPU と GPU の差は最大0.2ポイント。Haas-ja の ja CER は GPU 3.5%・CPU 3.6%。CPU の p50 は Cohere 2.0 が約4.0〜5.7秒、Nano が約1.2〜1.7秒、Haas-ja が1.6秒。

生の入力テキスト・認識結果・各発話の遅延 JSON は `D:\VRCT-PF-VRCT-08-eval-2026-12-09\results\gpu-speech\` と `D:\VRCT-PF-VRCT-08-eval-2026-12-09\results\cpu-speech\` 以下。Whisper の未完了試行ログと入力 JSON は `results\gpu\` と `results\gpu-smoke\` にある。大きな音声・重み・JSON は commit しない。

## VRChat 稼働中の 5 分計測手順

評価データ・speech.exe・モデルを配置済みの同じ PC で VRChat と SteamVR を起動してから、次の 2 行を PowerShell で実行する。`--limit 5` は各言語 5 文の短時間比較で、全 50 文の結果は下の生 JSON を参照する。Whisper turbo は今回の CTranslate2 GPU 呼び出しが停止したため、この短時間手順には含めない。

```powershell
cd D:\orca\workspaces\VRCT\pf-vrct-08-speechcpp-cohere
python tools\eval_engines\run_eval.py --root D:\VRCT-PF-VRCT-08-eval-2026-12-09 --only asr --engines haas-ja,qwen3-asr-1.7b,cohere-transcribe-2.0,cohere-transcribe-2.0-nano --devices gpu --limit 5 --results results\vrchat-smoke
```

結果は `D:\VRCT-PF-VRCT-08-eval-2026-12-09\results\vrchat-smoke\summary.md`、発話ごとの JSON は同じフォルダーに保存される。実行バイナリは `D:\VRCT-PF-VRCT-08-eval-2026-12-09\bin\speech-0.15.0\speech.exe`。
Whisper 用の評価バイナリは `native\target\release\examples\eval_local.exe`。未ビルドの場合は `cd native; cargo build --release -p vrct-backend --example eval_local` を先に実行する。
