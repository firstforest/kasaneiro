// 大きい絵を自動で保存している間に、画面がどれだけ引っかかるかを本物の GPU で計る(CI では回さない)
//   node web/draft-stall.mjs <配信するディレクトリ> [キャンバスの一辺。省くと A4 縦] [software]
// 環境変数 CHROME に、使う Chrome の実行ファイルを渡せる
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { extname, join, resolve } from "node:path";

const { chromium } = createRequire(import.meta.url)("playwright");

const root = resolve(process.argv[2] ?? "target/web-dist-release");
const side = Number(process.argv[3] ?? 0);
const software = process.argv[4] === "software";
const A4 = { width: 1664, height: 2352, render_width: 2496, render_height: 3528 };
const size = side ? { width: side, height: side, render_width: side, render_height: side } : A4;
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const SOFTWARE_GPU = [
  "--use-webgpu-adapter=swiftshader",
  "--enable-features=Vulkan",
  "--use-vulkan=swiftshader",
  "--use-angle=swiftshader",
];

function watchSaves() {
  window.savingSince = null;
  window.saves = [];
  window.frames = [];
  window.gaps = [];
  const open = FileSystemFileHandle.prototype.createWritable;
  FileSystemFileHandle.prototype.createWritable = function (...args) {
    window.savingSince = performance.now();
    return open.apply(this, args);
  };
  const close = FileSystemWritableFileStream.prototype.close;
  FileSystemWritableFileStream.prototype.close = async function () {
    await close.call(this);
    window.saves.push(performance.now() - window.savingSince);
    window.savingSince = null;
  };
  let lastFrame = null;
  const watchFrame = (now) => {
    if (lastFrame !== null) window.frames.push({ ms: now - lastFrame, saving: window.savingSince !== null });
    lastFrame = now;
    requestAnimationFrame(watchFrame);
  };
  requestAnimationFrame(watchFrame);
  const channel = new MessageChannel();
  let lastTurn = performance.now();
  channel.port1.onmessage = () => {
    const now = performance.now();
    window.gaps.push({ ms: now - lastTurn, saving: window.savingSince !== null });
    lastTurn = now;
    setTimeout(() => channel.port2.postMessage(0), 0);
  };
  channel.port2.postMessage(0);
}

/** 自動で保存された絵のメタ情報を使って、指定の大きさの白い絵に置き換える */
async function replaceDraft(size) {
  const directory = await navigator.storage.getDirectory();
  const handle = await directory.getFileHandle("kasaneiro-draft.kasane");
  const saved = await handle.getFile();
  const metaLength = new DataView(await saved.slice(4, 8).arrayBuffer()).getUint32(0, true);
  const meta = { ...JSON.parse(await saved.slice(8, 8 + metaLength).text()), ...size, journal_len: null };
  const json = new TextEncoder().encode(JSON.stringify(meta));
  const file = await handle.createWritable();
  await file.write(saved.slice(0, 4));
  await file.write(new Uint32Array([json.length]));
  await file.write(json);
  const zeros = new Uint8Array(8 << 20);
  let left = size.width * size.height * 48 + size.render_width * size.render_height * 12;
  const total = left;
  while (left > 0) {
    await file.write(zeros.subarray(0, Math.min(left, zeros.length)));
    left -= zeros.length;
  }
  await file.close();
  return total;
}

/** 数百万件になるので、ページの中でまとめる */
function summarize() {
  const summary = (entries) => {
    const ms = entries.map((e) => e.ms).sort((a, b) => a - b);
    const at = (ratio) => Number((ms[Math.floor((ms.length - 1) * ratio)] ?? 0).toFixed(1));
    return { 回数: ms.length, 中央値ms: at(0.5), "99%ms": at(0.99), 最大ms: at(1) };
  };
  return {
    "描き直しの間隔(ふだん)": summary(window.frames.filter((f) => !f.saving)),
    "描き直しの間隔(保存中)": summary(window.frames.filter((f) => f.saving)),
    "ページが止まった長さ(ふだん)": summary(window.gaps.filter((g) => !g.saving)),
    "ページが止まった長さ(保存中)": summary(window.gaps.filter((g) => g.saving)),
  };
}

const server = createServer(async (req, res) => {
  const path = new URL(req.url, "http://localhost").pathname;
  const file = join(root, path === "/" ? "index.html" : path);
  try {
    const body = await readFile(file);
    res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const browser = await chromium.launch({
  ...(process.env.CHROME ? { executablePath: process.env.CHROME } : { channel: "chromium" }),
  headless: software,
  args: ["--enable-unsafe-webgpu", ...(software ? SOFTWARE_GPU : [])],
});

async function stroke(page, y) {
  await page.mouse.move(340, y);
  await page.mouse.down();
  await page.mouse.move(460, y, { steps: 30 });
  await page.mouse.up();
}

try {
  const page = await browser.newPage({ viewport: { width: 900, height: 600 } });
  page.on("pageerror", (e) => console.error(`例外: ${e.message}`));
  await page.addInitScript(watchSaves);
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForFunction(() => window.frames.length > 10 && document.getElementById("status").textContent === "");
  await page.waitForFunction(async () => (await navigator.locks.query()).held.some((lock) => lock.name === "kasaneiro-draft"));
  await page.evaluate(() => (window.frames = []));
  await page.waitForFunction(() => window.frames.length > 10);
  await page.waitForTimeout(1000);
  console.log("GPU:", await page.evaluate(async () => {
    const { vendor, architecture, description } = (await navigator.gpu.requestAdapter()).info;
    return `${vendor} ${architecture} ${description}`;
  }));
  await stroke(page, 120);
  await page.waitForFunction(() => window.saves.length > 0, null, { timeout: 90_000 });
  const bytes = await page.evaluate(replaceDraft, size);
  const reloaded = Date.now();
  await page.reload();
  await page.waitForFunction(() => localStorage.getItem("kasaneiro-draft-opening") !== null, null, { timeout: 90_000 });
  await page.waitForFunction(() => localStorage.getItem("kasaneiro-draft-opening") === null, null, { timeout: 90_000 });
  console.log(`絵の大きさ: ${Math.round(bytes / 1e6)} MB、開くまで: ${Date.now() - reloaded} ms`);
  await page.waitForTimeout(2000);
  await page.evaluate(() => {
    window.frames = [];
    window.gaps = [];
    window.saves = [];
  });
  await stroke(page, 120);
  await page.waitForFunction(() => window.savingSince !== null, null, { timeout: 90_000 });
  for (let y = 130; y < 250 && (await page.evaluate(() => window.savingSince !== null)); y += 10) await stroke(page, y);
  await page.waitForFunction(() => window.saves.length > 0, null, { timeout: 90_000 });
  console.log(`保存にかかった時間: ${Math.round(await page.evaluate(() => window.saves[0]))} ms`);
  console.table(await page.evaluate(summarize));
  await page.screenshot({ path: "target/draft-stall.png" }).catch(() => {});
} finally {
  await browser.close();
  server.close();
}
