# VRCTビルドガイド

このドキュメントでは、VRCTプロジェクトのビルド方法について説明します。

## 目次

- [必要な環境](#必要な環境)
- [初回セットアップ](#初回セットアップ)
- [ビルドの種類](#ビルドの種類)
- [開発ビルド](#開発ビルド)
- [リリースビルド](#リリースビルド)
- [ビルドプロセスの詳細](#ビルドプロセスの詳細)
- [トラブルシューティング](#トラブルシューティング)

## 必要な環境

### 必須ソフトウェア

- **Node.js** (npm含む)
- **Python 3.x** (Rust のクレートのライセンス表 `tools/collect_rust_licenses.py` の生成用。開発・ビルド・リリースには不要)
- **Rust** (Tauri とバックエンド用。MSVC ツールチェーン)
- **Git**

### 推奨環境

- Windows 10/11
- メモリ: 8GB以上
- ストレージ: 5GB以上の空き容量

## 初回セットアップ

### 1. リポジトリのクローン

```bash
git clone <repository-url>
cd VRCT
```

### 2. Node.js依存関係のインストール

```bash
npm install
```

### 3. バックエンドの依存

バックエンドは Rust 製 (`native/vrct-backend`、出力は `VRCT-sidecar.exe`) です。
DLL (CTranslate2・ONNX Runtime・OpenVR など)、Sudachi の辞書、Silero VAD、
RapidOCR のモデルは `native/third_party.toml` に版と SHA-256 が書いてあり、
ビルド時に `cargo xtask fetch-native` が取得・検証して `native/third_party/` に置きます
（`build-sidecar` の中で自動実行。手動の準備は不要）。

> **注意**: CUDA版を使用する場合は、CUDA 12.8対応のNVIDIA GPUドライバーが必要です。
> CUDA Toolkit のインストールは不要です。ctranslate2 が使う cuBLAS / cuDNN は
> `fetch-native --cuda` が `nvidia-*-cu12` wheel から取り出し、ビルド時に同梱されます。

## ビルドの種類

VRCTには3つのエディションがあります。

### CPU版
標準的なCPUで動作するバージョン。GPUは不要。

### CUDA版
NVIDIA GPUを活用した高速処理版。CUDA対応GPUが必要。

### AMD版
Radeon RX 7000 / 9000 シリーズ、Ryzen AI 300 / Strix Halo の対応 iGPU（gfx1150 / gfx1151）で動作します。
HIP ランタイム（`amdhip64_7.dll`）を含む最近の AMD Adrenalin ドライバーが必要です。
ドライバーや GPU が対応していない場合は CPU で動作します。

## 開発ビルド

開発中にアプリケーションを実行・テストするためのビルドです。

### CPU版の開発ビルド

```bash
npm run dev
```

このコマンドは以下を実行します:
1. 実行中のプロセスを終了 (`task-kill`)
2. ビルドファイルのクリーンアップ (`clean`)
3. バックエンドのビルド (`build-sidecar`)
4. ViteとTauriの開発サーバー起動

### CUDA版の開発ビルド

```bash
npm run dev-cuda
```

CPU版と同様ですが、cuBLAS / cuDNN を同梱したバックエンドをビルドします (`build-sidecar-cuda`)。

### AMD版の開発ビルド

`npm run dev-amd` は `build-sidecar-amd` で ROCm ライブラリを配置してから開発サーバーを起動します。

### UIのみの開発

バックエンドのビルドをスキップして、UIのみを開発する場合:

```bash
npm run dev-ui
```

### 高速開発ビルド（推奨: 日常検証用）

インストーラー用の配置を毎回作らず、dev 用 sidecar ラッパーから、`native/` に配置した
バックエンド（`native/target/sidecar-stage/VRCT-sidecar.exe`）を直接起動する高速ループです。
バックエンドを作り直したときも、配置し直してアプリを再起動するだけで反映されます。

```bash
npm run dev-fast
```

`dev-fast` の前に、`native/` でバックエンドをビルドして配置しておきます
（設定ファイル・ログは `native/target/sidecar-stage/` に書かれます。`fetch-native` と `stage-sidecar` には CUDA 版なら `--cuda`、AMD 版なら `--amd` を付けます）:

```bash
cd native
cargo xtask fetch-native
cargo xtask build-nllb --work <ビルド用フォルダー>
cargo build -p vrct-backend --bin VRCT-sidecar
cargo xtask stage-sidecar --out target\sidecar-stage
```

`dev-fast` は以下を実行します:

1. 実行中のプロセスを終了 (`task-kill`)
2. dev 用 sidecar ラッパー（`utils/dev_sidecar/`, Rust 製の薄いバイナリ）を
   ビルドして `src-tauri/bin/` に配置 (`sidecar-dev`)
3. Vite と Tauri の開発サーバー起動 (`dev-ui`)

配布形式そのものを確認したい場合は `npm run dev` / `npm run build` を使ってください。

## リリースビルド

配布用のインストーラーを作成するビルドです。
サイドカーの配置には、先に [nllb.cpp のソースビルド](../native/README.md#nllbcpp-のビルドと検証用モデル) が必要です。
ビルド済みの nllb.cpp は CPU・CUDA・AMD 版で共通です。

### CPU版のリリースビルド

```bash
npm run build
```

または、ZIP形式でパッケージング:

```bash
npm run release
```

生成されるファイル:
- インストーラー: `src-tauri/target/release/bundle/nsis/`
- ZIPファイル: `VRCT.zip` (releaseコマンド使用時)

### CUDA版のリリースビルド

```bash
npm run build-cuda
```

または、ZIP形式でパッケージング:

```bash
npm run release-cuda
```

生成されるファイル:
- インストーラー: `src-tauri/target/release/bundle/nsis/`
- ZIPファイル: `VRCT_cuda.zip` (release-cudaコマンド使用時)

### AMD版のリリースビルド

`npm run build-amd` でインストーラーを生成します。`npm run release-amd` は同じビルドを行い、配布用の `VRCT_amd.zip` も生成します。

### 全エディションのビルド

CPU 版、CUDA 版、AMD 版を順にビルドして ZIP にまとめるには、次を実行します。

```bash
npm run release-all
```

## ビルドプロセスの詳細

### バージョン管理

バージョンは `package.json` の `version` だけで決まります。書き写す手順はありません。

- Tauri（アプリ・NSISインストーラーの表示とメタデータ）: `src-tauri/tauri.conf.json` の `version` が `"../package.json"` を指していて、ビルド時に読む
- バックエンド: ビルド時に `package.json` を読む (`native/vrct-backend/build.rs`)
- CI: タグの版と `package.json` の版が違えばリリースを止める

### どこにバージョンを設定すればReleaseに反映されるか

- **設定箇所**: `package.json` の `version` だけ。
- **成果物への影響**:
	- インストーラー（NSIS）は `package.json` の `version` をプロダクトバージョンとして反映。
	- 配布 ZIP の名前はインストーラーとリリースワークフローで共通です（`VRCT.zip`、`VRCT_cuda.zip`、`VRCT_amd.zip`）。

### バックエンドのビルド

#### CPU版

```bash
npm run build-sidecar
```

実行内容 (`bat/build.bat`、`native/` で):

- `cargo xtask fetch-native` — DLL・辞書・モデル・ライセンスを取得し SHA-256 を検証
- `cargo build --release -p vrct-backend --bin VRCT-sidecar`
- `cargo xtask stage-sidecar --release` — exe と `_internal/` を `src-tauri/bin/` に配置

`_internal/` の中身:

- DLL (ctranslate2・onnxruntime・openvr_api・OpenBLAS・`rime.dll` など)
- `translation_settings/`, `fonts/`, `sudachi/` (system.dic), `silero/`, `speech/` (speech.cpp — `speech.exe` と、その隣で読む `ggml*.dll`), `ocr/` (YOLOX と RapidOCR のモデル)
- `nllb/` と `nllb/cpu/` — nllb-server.exe と各版の ggml DLL
- `rime/opencc/` — VR キーボードの繁体字・簡体字の変換データ (辞書は同梱せず、VR UI を初めて ON にしたときに `ime/` へ取得)
- `licenses/` — 同梱物のライセンス。Rust のクレートの分は `native/vrct-backend/THIRD_PARTY_LICENSES.txt`
  （依存を変えたら `python tools/collect_rust_licenses.py native/vrct-backend` で作り直す）

#### CUDA版

```bash
npm run build-sidecar-cuda
```

CPU版の手順に `--cuda` を付けたもの (`bat/build_cuda.bat`)。cuBLAS / cuDNN の DLL が `_internal/` に加わります。

#### AMD版

`npm run build-sidecar-amd`（`bat/build_amd.bat`）は `fetch-native` と `stage-sidecar` に `--amd` を指定します。実行ファイルは全版共通で、AMD 版には `_internal/ct2-rocm/` とそのライセンスが加わります。

### フロントエンドのビルド

```bash
npm run vite-build
```

Viteを使用してフロントエンド（React）をビルドし、`dist/` ディレクトリに出力します。

### Tauriアプリケーションのビルド

```bash
npm run tauri build
```

Tauriを使用して最終的なデスクトップアプリケーションをビルドします。

## GitHub ActionsでのRelease自動化

Windows用のReleaseをGitHub Actionsで自動生成・公開する例です。`package.json` のバージョンをタグ・リリース名に使い、TauriのNSISインストーラーとZIPを添付します。

### 推奨トリガー

- タグプッシュ（例: `v*`）または手動実行（`workflow_dispatch`）

### サンプルワークフロー（Windows）

```yaml
name: Release (Windows)

on:
	workflow_dispatch: {}
	push:
		tags:
			- 'v*'

jobs:
	build-release-windows:
		runs-on: windows-latest

		steps:
			- name: Checkout
				uses: actions/checkout@v4

			- name: Setup Node
				uses: actions/setup-node@v4
				with:
					node-version: '20'

			- name: Setup Rust
				uses: dtolnay/rust-toolchain@stable

			- name: Install dependencies
				run: |
					npm ci

			- name: Build (CPU)
				run: |
					npm run build

			- name: Package ZIP (CPU)
				run: |
					cd native && cargo run -q --release -p xtask -- release-zip --out ../VRCT.zip

			- name: Read version from package.json
				id: pkg
				shell: pwsh
				run: |
					$version = (Get-Content package.json | ConvertFrom-Json).version
					echo "version=$version" >> $env:GITHUB_OUTPUT

			- name: Upload artifacts
				uses: actions/upload-artifact@v4
				with:
					name: VRCT-windows-${{ steps.pkg.outputs.version }}
					path: |
						src-tauri/target/release/bundle/nsis/**/*
						VRCT.zip

			- name: Create GitHub Release
				uses: softprops/action-gh-release@v2
				with:
					tag_name: v${{ steps.pkg.outputs.version }}
					name: VRCT v${{ steps.pkg.outputs.version }}
					files: |
						src-tauri/target/release/bundle/nsis/**/*
						VRCT.zip
				env:
					GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
```

### ポイント
- バージョンは `package.json` だけを変えます（`tauri.conf.json` とバックエンドはビルド時にそこから読む）。
- アーティファクトのパスは既定構成に合わせています：
	- インストーラー: `src-tauri/target/release/bundle/nsis/`
	- ZIP: ルート直下の `VRCT.zip`
- 実際の `.github/workflows/release.yml` は `npm run release-all` で全版を作り、3 つの ZIP と各 `.sha256` を Hugging Face の同じリビジョンに公開します。GitHub Release には共通インストーラーとその `.sha256` を添付します。

## ユーティリティコマンド

### クリーンアップ

```bash
npm run clean
```

以下のディレクトリを削除します:
- `build/`
- `dist/`
- `src-tauri/bin/`
- `src-tauri/target/`

Rust のインクリメンタルビルド結果 (`src-tauri/target/`) を残したい場合は
`--soft` 版を使ってください:

```bash
npm run clean-soft
```

こちらは `build/`, `dist/`, `src-tauri/bin/` のみを削除します。

### プロセスの強制終了

```bash
npm run task-kill
```

VRCTに関連する実行中のプロセスを終了します。

## ディレクトリ構成

```
VRCT/
├── bat/                    # バッチスクリプト
│   ├── build.bat          # CPU版バックエンドのビルドと配置
│   ├── build_cuda.bat     # CUDA版バックエンドのビルドと配置
│   ├── build_amd.bat      # AMD版バックエンドのビルドと配置
│   └── sidecar_dev.bat    # dev-fast用sidecarラッパービルド
├── native/                # Rust バックエンド (vrct-backend) とその部品、xtask
│   ├── data/             # 配布に入れるデータ (翻訳設定・フォント・OCR モデルなど)
│   └── third_party.toml  # 同梱する DLL・辞書・モデルの版と SHA-256
├── src-tauri/             # Tauriアプリケーション設定
│   ├── bin/              # ビルド済みバックエンドと _internal（生成）
│   └── target/           # Tauriビルド出力（生成）
├── src-ui/               # Reactフロントエンドソースコード
├── utils/                # ユーティリティスクリプト
│   ├── clean.js         # クリーンアップスクリプト
│   ├── dev_sidecar/     # dev-fast用の、配置済みバックエンドを起動するラッパー(Rust)
└── package.json          # Node.js設定とバージョン管理 (版はここだけ)
```

## トラブルシューティング

### ビルドが失敗する

1. クリーンアップを実行:
```bash
npm run clean
```

2. Node.js依存関係を再インストール:
```bash
npm install
```

3. 再度ビルド:
```bash
npm run build
```

### CUDA版が動作しない

- NVIDIA GPUドライバーが最新か確認（CUDA Toolkit のインストールは不要）
- `_internal/` に `cublas64_12.dll` / `cudnn64_9.dll` などの CUDA の DLL があるか確認
  (`build-sidecar-cuda` で入る)。ctranslate2 はGPU実行時にこれらを
  実行時ロードする。無ければGPUは計算デバイス一覧に出ない

### プロセスが残っている

```bash
npm run task-kill
```

を実行して、すべてのVRCTプロセスを終了してください。

## 参考情報

### バージョン管理フロー

1. `package.json` のバージョンを更新
2. ビルドすれば、アプリ・インストーラー・バックエンドのすべてに反映される

## β版リリース

実際のリリースは `.github/workflows/release.yml` が `v*` タグのpushで自動実行しますが、
タグ名に `-beta` または `-rc` を含めることで、公開先を本番と分離したβ版として配布できます。

### リリース手順

1. `package.json` の `version` を `3.5.0-beta.1` のようなpre-release識別子付きの値にする
2. `v3.5.0-beta.1` のようなタグを打ってpush

```bash
git tag v3.5.0-beta.1
git push origin v3.5.0-beta.1
```

### 本番版との違い

| 項目 | 本番版 (`v3.5.0`) | β版 (`v3.5.0-beta.1`) |
|---|---|---|
| GitHub Release | `prerelease: false` | `prerelease: true` |
| Hugging Face公開先 | `ms-software/VRCT` | `ms-software/VRCT-beta` |
| インストーラー(setup.exe)の既定ダウンロード元 | `ms-software/VRCT` | `ms-software/VRCT-beta`(バージョン文字列の `-beta`/`-rc` から自動判定、または `/CHANNEL=` 指定) |

> **事前準備**: β用のHugging Faceリポジトリ `ms-software/VRCT-beta` は
> CIでは自動作成されないため、初回は手動で作成しておく必要があります。

### チャンネル切り替え・旧バージョンへのロールバック

GitHub Releasesで配布されるsetup.exeは、実行時にHugging Faceから本体一式を
ダウンロードするダウンローダー形式です。そのため、通常はGitHub Releasesの
古いバージョンのsetup.exeを取得しても、その時点の最新版がインストールされてしまいます。

チャンネル・バージョンの指定はGUI画面ではなく `/CHANNEL=` `/VERSION=` の
CLI引数でのみ行えます(setup.exe自体はどのバージョン・チャンネルのものでも
構いません)。setup.exeを単体でダブルクリックした場合はこれらの引数が付かない
ため、CPU / NVIDIA GPU / AMD GPU の選択のみでビルド元チャンネルの最新版がインストールされます
(GUI上に選択肢を増やさないための意図的な設計です)。VRCT本体のUpdaterタブ
からの更新はこれらの引数を自動的に付与して起動します。

```bash
VRCT_setup.exe /CHANNEL=beta
VRCT_setup.exe /VERSION=3.4.2
```

`/VERSION=` を指定した場合は、そのバージョン文字列に `-beta` または `-rc` が
含まれるかどうかで自動的にダウンロード元リポジトリ(`ms-software/VRCT` /
`ms-software/VRCT-beta`)を判定します(`/CHANNEL=` の指定より優先されます)。
`/VERSION=` を指定しない場合は `/CHANNEL=`(省略時はこのsetup.exe自身が
ビルドされたチャンネル)の最新版をダウンロードします。指定したバージョンが
Hugging Face上に存在しない場合はダウンロードに失敗し、インストールが
中断されます。

### リリースパッケージの内容

ZIPファイルには以下が含まれます:
- `VRCT.exe` - メインアプリケーション
- `VRCT-sidecar.exe` - バックエンド (Rust)
- `_internal/` - 必要な依存ファイル

## ライセンス

プロジェクトのライセンスについては、`LICENSE` ファイルを参照してください。
