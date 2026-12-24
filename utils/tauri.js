// tauri の CLI。環境変数 VRCT_SIDECAR=1 があれば、バックエンドを VRCT.exe に入れず、VRCT-sidecar.exe を起動する版を作る。
// 画面は、どちらの版かを起動のときに Rust 側へ聞く (connect_backend) ので、切り替えはここだけ
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
if (process.env.VRCT_SIDECAR === "1" && ["build", "dev"].includes(args[0])) {
    // sidecar.conf.json: VRCT-sidecar.exe の同梱と、画面からの起動の許可
    args.push("--config", fileURLToPath(new URL("../src-tauri/sidecar.conf.json", import.meta.url)), "--", "--no-default-features");
}

const cli = createRequire(import.meta.url).resolve("@tauri-apps/cli/tauri.js");
const result = spawnSync(process.execPath, [cli, ...args], { stdio: "inherit" });
if (result.error) console.error(result.error.message);
process.exit(result.status ?? 1);
