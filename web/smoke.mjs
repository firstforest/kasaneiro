// Web 版の起動確認: ビルドした静的ファイルを Chromium(ソフトウェア描画の WebGPU)で開き、
// エラーなく起動して、1本描くと絵が変わること、保存したファイルを開き直すと絵が戻ること、
// ページを更新しても絵が残ること、制作過程の動画ができることを見る。公開の前に回し、失敗したら公開しない。
//   node web/smoke.mjs <配信するディレクトリ> [スクショの置き場所]
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { extname, join, resolve } from "node:path";

const { chromium } = createRequire(import.meta.url)("playwright");

const root = resolve(process.argv[2] ?? "target/web-dist-release");
const out = resolve(process.argv[3] ?? "target/web-smoke");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };

// 900×600 の窓での位置。パネルの配置を変えて外れたら、スクショを見て直す
const BLUE = { x: 649, y: 226 };
const STROKE = { x0: 330, x1: 510, y: 174 };
const CANVAS = { x: 308, y: 42, width: 268, height: 268 };
const MIN_BLUE = 500;
// 「名前を付けて保存」のモーダル(窓の中央に出る)とファイルメニューの部品
const WORK = { name: { x: 420, y: 296 }, save: { x: 543, y: 296 } };
const FILE_MENU = { x: 35, y: 16 };
const OPEN = { x: 60, y: 76 };
const EXPORT_PNG = { x: 75, y: 235 };
const CLEAR = { x: 45, y: 304 };
const CONFIRM_CLEAR = { x: 285, y: 320 };
const EMPTY_PANEL = { x: 150, y: 450 };
const KEEP_DRAFT = { x: 463, y: 315 };
const DISCARD_DRAFT = { x: 560, y: 313 };
// 「制作過程の動画」のモーダル。「取り消し」と「動画を保存」は同じ所に出る
const EXPORT_VIDEO = { x: 110, y: 261 };
const VIDEO = {
  start: { x: 270, y: 402 },
  bar: { x: 290, y: 284, width: 320, height: 20 },
  cancel: { x: 328, y: 337 },
  save: { x: 334, y: 326 },
  close: { x: 422, y: 326 },
};

/** アプリは常に描き直すので、遅いソフトウェア描画では撮影の番が回ってこない。requestAnimationFrame を止められるようにする */
function holdableFrames() {
  const request = window.requestAnimationFrame.bind(window);
  const waiting = [];
  window.holdFrames = false;
  window.frameCount = 0;
  window.requestAnimationFrame = (f) =>
    request((t) => {
      if (window.holdFrames) return waiting.push(f);
      window.frameCount++;
      f(t);
    });
  window.resumeFrames = () => {
    window.holdFrames = false;
    waiting.splice(0).forEach((f) => window.requestAnimationFrame(f));
  };
}

/** 書き出しが終わったことは画面の文字でしか分からないので、圧縮の終わりを数えて待つ */
function countFinishedMovies() {
  window.finishedMovies = 0;
  const flush = VideoEncoder.prototype.flush;
  VideoEncoder.prototype.flush = async function () {
    await flush.call(this);
    window.finishedMovies++;
  };
}

/** headless では2つ目のタブの画面を撮れないので、保存した絵のファイルに触ったかどうかを数える */
function countDraftAccess() {
  window.lockAsks = 0;
  window.draftAccesses = 0;
  const request = LockManager.prototype.request;
  LockManager.prototype.request = function (...args) {
    window.lockAsks++;
    return request.apply(this, args);
  };
  const getDirectory = StorageManager.prototype.getDirectory;
  StorageManager.prototype.getDirectory = function () {
    window.draftAccesses++;
    return getDirectory.call(this);
  };
}

/** 動画を再生して、大きさと、最後のコマの中の青い画素の数を返す */
async function playToEnd(page, bytes) {
  const player = await page.context().browser().newPage();
  const played = await player.evaluate(async (b64) => {
    const video = document.createElement("video");
    const happens = (event) =>
      new Promise((done, fail) => {
        video.addEventListener(event, done, { once: true });
        video.addEventListener("error", () => fail(new Error(`動画を再生できない: ${video.error?.message}`)), { once: true });
      });
    const loaded = happens("loadeddata");
    video.src = `data:video/mp4;base64,${b64}`;
    await loaded;
    const sought = happens("seeked");
    video.currentTime = video.duration - 0.05;
    await sought;
    const { videoWidth: width, videoHeight: height, duration } = video;
    const context = new OffscreenCanvas(width, height).getContext("2d");
    context.drawImage(video, 0, 0);
    const { data } = context.getImageData(0, 0, width, height);
    let blue = 0;
    for (let i = 0; i < data.length; i += 4) if (data[i + 2] > data[i] + 20) blue++;
    return { width, height, duration, blue };
  }, bytes.toString("base64"));
  await player.close();
  return played;
}

/** 描き直しを止めて画面を撮り、キャンバスの中の、紙よりはっきり青い画素の数を返す */
async function shoot(page, name, area = CANVAS) {
  await page.evaluate(() => (window.holdFrames = true));
  const png = (await page.screenshot({ path: join(out, name) })).toString("base64");
  const count = await page.evaluate(
    async ([b64, { x, y, width, height }]) => {
      const bitmap = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob());
      const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext("2d");
      context.drawImage(bitmap, 0, 0);
      const { data } = context.getImageData(x, y, width, height);
      let blue = 0;
      for (let i = 0; i < data.length; i += 4) if (data[i + 2] > data[i] + 20) blue++;
      return blue;
    },
    [png, area],
  );
  await page.evaluate(() => window.resumeFrames());
  return count;
}

/** 進み具合の帯が途中まで伸びるのを待つ */
async function progress(page, name) {
  const finished = await page.evaluate(() => window.finishedMovies);
  while ((await page.evaluate(() => window.finishedMovies)) === finished) {
    const filled = (await shoot(page, name, VIDEO.bar)) / (VIDEO.bar.width * VIDEO.bar.height);
    if (filled > 0.05 && filled < 0.95) return;
    await frames(page, 2);
  }
  throw new Error("動画を書き出している間、進み具合が出ない");
}

/** 1フレームが長いソフトウェア描画でも次の画面を待てるように、時間でなくフレームの数で待つ */
async function frames(page, n) {
  const until = (await page.evaluate(() => window.frameCount)) + n;
  await page.waitForFunction((m) => window.frameCount >= m, until, { timeout: 60_000 });
}

async function click(page, { x, y }) {
  await page.mouse.move(x, y);
  await frames(page, 2);
  // 押したまま 0.8 秒たつと egui はクリックと見なさないので、間のフレームを待たずに離す
  await page.mouse.down();
  await page.mouse.up();
  await frames(page, 2);
}

/** まだ名前のない絵では名前を聞くモーダルが開き、名前があればその名前で保存する */
async function pressSave(page) {
  await page.keyboard.down("Control");
  await page.keyboard.down("s");
  await frames(page, 2);
  await page.keyboard.up("s");
  await page.keyboard.up("Control");
  await frames(page, 2);
}

async function open(page) {
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForFunction(() => document.getElementById("status").textContent === "", null, { timeout: 60_000 });
  await page.waitForTimeout(3000);
  await frames(page, 10);
}

const DRAFT = "kasaneiro-draft.kasane";

/** ブラウザの中に自動で保存した絵の大きさ。無ければ 0 */
async function draftSize(page) {
  return page.evaluate(async (name) => {
    const directory = await navigator.storage.getDirectory();
    const handle = await directory.getFileHandle(name).catch(() => null);
    return handle ? (await handle.getFile()).size : 0;
  }, DRAFT);
}

async function waitForDraft(page, ready) {
  const until = Date.now() + 60_000;
  while (!ready(await draftSize(page), await page.evaluate(() => localStorage.getItem("kasaneiro-draft") ?? ""))) {
    if (Date.now() > until) throw new Error("ブラウザの中の絵が、描いたものに追いつかない");
    await page.waitForTimeout(200);
  }
}

async function breakDraft(page) {
  await page.evaluate(async (name) => {
    const directory = await navigator.storage.getDirectory();
    const file = await (await directory.getFileHandle(name, { create: true })).createWritable();
    await file.write("壊れた絵");
    await file.close();
    localStorage.setItem("kasaneiro-draft", '{"work_file":"broken.kasane","unsaved":true}');
  }, DRAFT);
}

async function download(page, action, name) {
  const [file] = await Promise.all([page.waitForEvent("download", { timeout: 60_000 }), action()]);
  const path = join(out, name);
  await file.saveAs(path);
  return { path, name: file.suggestedFilename(), bytes: await readFile(path) };
}

// 名前の付いた作品では、Ctrl+S が名前を聞かずに同じ名前で保存する
async function resave(page, when) {
  const { name } = await download(page, () => pressSave(page), "again.kasane");
  if (name !== "smoke.kasane") errors.push(`${when}の Ctrl+S で保存した名前が違う: ${name}`);
}

async function pickerAccept(page) {
  await click(page, FILE_MENU);
  const [chooser] = await Promise.all([page.waitForEvent("filechooser", { timeout: 60_000 }), click(page, OPEN)]);
  return { chooser, accept: await chooser.element().getAttribute("accept") };
}

function pretendDesktopSiteOnIpad() {
  Object.defineProperty(navigator, "userAgent", { configurable: true, value: "Mozilla/5.0 (Macintosh) Safari" });
  Object.defineProperty(navigator, "maxTouchPoints", { configurable: true, value: 5 });
}

function stopPretending() {
  delete navigator.userAgent;
  delete navigator.maxTouchPoints;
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

const errors = [];
// 既定の headless shell は WebGPU の canvas を画面に出せないので、本体の Chromium を headless で使う
const browser = await chromium.launch({
  channel: "chromium",
  args: [
    "--enable-unsafe-webgpu",
    "--use-webgpu-adapter=swiftshader",
    "--enable-features=Vulkan",
    "--use-vulkan=swiftshader",
    "--use-angle=swiftshader",
  ],
});
let page;
try {
  await mkdir(out, { recursive: true });
  const context = await browser.newContext({ viewport: { width: 900, height: 600 } });
  page = await context.newPage();
  page.on("pageerror", (e) => errors.push(`例外: ${e.message}`));
  page.on("console", (m) => m.type() === "error" && !m.location().url.endsWith("/favicon.ico") && errors.push(m.text()));
  await page.addInitScript(holdableFrames);
  await page.addInitScript(countFinishedMovies);
  await open(page);
  const blank = await shoot(page, "before.png");

  // 青を筆に取って(押している間増える)横に1本引き、カーソルの輪をキャンバスの外へどける
  await page.mouse.move(BLUE.x, BLUE.y);
  await page.mouse.down();
  await page.waitForTimeout(1500);
  await page.mouse.up();
  await page.mouse.move(STROKE.x0, STROKE.y);
  await page.mouse.down();
  await page.mouse.move(STROKE.x1, STROKE.y, { steps: 12 });
  await page.waitForTimeout(500);
  await page.mouse.up();
  await page.mouse.move(420, 450);
  await page.waitForTimeout(1500);
  const drawn = await shoot(page, "after.png");
  console.log(`青い画素: 描く前 ${blank} → 描いた後 ${drawn}`);
  if (blank !== 0 || drawn < MIN_BLUE) errors.push("1本描いても、キャンバスに青い線が出ない");

  await waitForDraft(page, (size) => size > 0);
  await open(page);
  const resumed = await shoot(page, "resumed.png");
  console.log(`青い画素: 更新した後 ${resumed}`);
  if (Math.abs(resumed - drawn) > drawn * 0.2) errors.push(`更新すると絵が変わる: ${drawn} → ${resumed}`);

  await click(page, FILE_MENU);
  const png = await download(page, () => click(page, EXPORT_PNG), "export.png");
  if (png.bytes.toString("latin1", 1, 4) !== "PNG") errors.push("書き出した画像が PNG でない");

  await pressSave(page);
  await click(page, WORK.name);
  await page.keyboard.insertText("smoke");
  await frames(page, 2);
  const work = await download(page, () => click(page, WORK.save), "smoke.kasane");
  console.log(`保存した作品: ${work.bytes.length} バイト`);
  await resave(page, "保存した直後");

  await open(page);
  await resave(page, "保存してすぐ更新した後");

  // 同じブラウザの別のタブは、先に開いたタブの絵を上書きしない
  const other = await context.newPage();
  await other.addInitScript(countDraftAccess);
  await other.goto(page.url());
  await other.waitForFunction(() => window.lockAsks >= 3, null, { timeout: 60_000 });
  if ((await other.evaluate(() => window.draftAccesses)) !== 0) errors.push("2つ目のタブが、自動で保存した絵に触る");
  await other.close();

  // サイトのデータを禁じたブラウザでは自動で保存しないが、ほかの操作は効く
  const forbidden = await context.newPage();
  await forbidden.addInitScript(holdableFrames);
  await forbidden.addInitScript(() => {
    LockManager.prototype.request = () => Promise.reject(new DOMException("禁止", "SecurityError"));
  });
  await open(forbidden);
  // 一度も押していないページには、キーが届かないことがある
  await click(forbidden, EMPTY_PANEL);
  await pressSave(forbidden);
  await click(forbidden, WORK.name);
  await forbidden.keyboard.insertText("forbidden");
  await frames(forbidden, 2);
  await download(forbidden, () => click(forbidden, WORK.save), "forbidden.kasane");
  await forbidden.close();

  await click(page, FILE_MENU);
  await click(page, CLEAR);
  await shoot(page, "clearing.png");
  await click(page, CONFIRM_CLEAR);
  await frames(page, 2);
  await open(page);
  if ((await shoot(page, "cleared.png")) !== 0) errors.push("全部消してすぐ更新すると、消した絵が戻る");

  // 壊れた絵では、捨てるまで描かせない
  await breakDraft(page);
  await open(page);
  await shoot(page, "broken-draft.png");
  const broken = await download(page, () => click(page, KEEP_DRAFT), "broken.kasane");
  if (broken.name !== "broken.kasane" || broken.bytes.toString() !== "壊れた絵") errors.push("開けない絵を、作品ファイルとして取り出せない");
  await click(page, DISCARD_DRAFT);
  await waitForDraft(page, (size) => size === 0);

  // 消した絵は、開き直しても戻らない。その白紙で、保存したファイルを開く
  await open(page);
  const reopened = await shoot(page, "reopened.png");
  await page.evaluate(pretendDesktopSiteOnIpad);
  const ipad = await pickerAccept(page);
  if (ipad.accept) errors.push(`iPad の選択画面では作品も選べなくなる絞り込みが付いている: ${ipad.accept}`);
  await page.evaluate(stopPretending);
  const { chooser, accept } = await pickerAccept(page);
  if (accept !== ".kasane") errors.push(`選択画面が作品ファイルに絞られていない: ${accept}`);
  await chooser.setFiles(work.path);
  await page.waitForTimeout(1000);
  await frames(page, 4);
  await page.mouse.move(420, 450);
  await frames(page, 2);
  const loaded = await shoot(page, "loaded.png");
  console.log(`青い画素: 開き直した白紙 ${reopened} → 作品 ${loaded}`);
  if (reopened !== 0 || loaded < MIN_BLUE) errors.push("保存した作品を開いても、描いた線が戻らない");

  await resave(page, "開いた後");

  // 開いた作品に入っている記録から、制作過程の動画を作る
  await click(page, FILE_MENU);
  await click(page, EXPORT_VIDEO);
  await click(page, VIDEO.start);
  await progress(page, "filming.png");
  await page.waitForFunction(() => window.finishedMovies === 1, null, { timeout: 240_000 });
  await page.waitForTimeout(1000);
  await frames(page, 4);
  await shoot(page, "filmed.png");
  const movie = await download(page, () => click(page, VIDEO.save), "timelapse.mp4");
  const played = await playToEnd(page, movie.bytes);
  console.log(`動画: ${movie.bytes.length} バイト ${JSON.stringify(played)}`);
  if (played.width !== 512 || played.height !== 512) errors.push("動画の大きさがキャンバスと違う");
  if (played.duration < 2 || played.blue < MIN_BLUE) errors.push("動画の最後に、描いた線が写っていない");
  await click(page, VIDEO.close);
  const afterFilming = await shoot(page, "after-filming.png");
  if (Math.abs(afterFilming - loaded) > loaded * 0.1) errors.push(`動画を作ると絵が変わる: ${loaded} → ${afterFilming}`);

  // 途中で取り消しても絵は元に戻る
  await click(page, FILE_MENU);
  await click(page, EXPORT_VIDEO);
  await click(page, VIDEO.start);
  await progress(page, "filming-again.png");
  await click(page, VIDEO.cancel);
  await page.waitForTimeout(2000);
  await frames(page, 4);
  const cancelled = await shoot(page, "cancelled.png");
  if (Math.abs(cancelled - loaded) > loaded * 0.1) errors.push(`動画を取り消すと絵が戻らない: ${loaded} → ${cancelled}`);
  if ((await page.evaluate(() => window.finishedMovies)) !== 1) errors.push("取り消したのに、動画を最後まで作った");
} catch (e) {
  errors.push(String(e));
  if (page) await shoot(page, "failed.png").catch(() => {});
} finally {
  await browser.close();
  server.close();
}
if (errors.length) {
  console.error(`Web 版の起動確認に失敗:\n${[...new Set(errors)].join("\n")}`);
  process.exit(1);
}
console.log("Web 版は起動し、描いて、更新しても絵が残り、保存して開き直し、動画にできた");
