# 設計の見直し: UI・描画エンジン・混色エンジン・音を差し替えられる crate 分割

2026-12-24 時点。基準コミットは `e3624de`。コードは変えていない。ビルドと GPU テストは回しておらず、「確認」はソースと `cargo tree` / `Cargo.lock` を読んで確かめたこと、「推定」は読んだ範囲からの見込み。

求められていること: crate が適切に分割され、UI・描画エンジン・混色エンジン・ライブペインティング用の音再生が独立した部品で、それぞれ別の実装に差し替えやすいこと。

## 結論

- **小さい crate を統合する必要はない。問題は 4 つの部品が出会う上の 2 つ(app 6.2k 行・gpu 4.2k 行)と、下の 2 つ(pigment・cue)の境界の引き方にある**。ドメイン crate の分け方と arch-check の仕組みはそのまま使える
- **推奨は案 B**: 具象型の crate 境界で 4 部品を分け、trait はほぼ置かない。crate は 27 → 31(`mix`・`cue-track`・`studio`・`oto` を足す)
  - 混色: `pigment`(顔料のデータと物性)から `mix`(色の計算)を分け、WGSL の混色関数を `mix_mixbox.wgsl` に切り出す。作品ファイルから latent のブロブを外す
  - 音: `cue` を合図の語彙だけの葉にし、追跡は `cue-track` へ。演奏と合成(music / synth)が描画のドメインと mixbox をリンクしなくなる
  - 描画エンジン: `gpu` から eframe を外し、キャンバスが Device / Queue を持つ。フレームを自分で進める(`step`)
  - UI: `PaintApp` から egui に触れない中身を `studio` crate へ出し、`app` は egui のウィジェットと入力だけにする
- **進め方は 6 段**。1〜3 段(音の語彙・混色・gpu の eframe 外し)は小さく、単独で価値がある(2a は 1 の `cue-track` の後に行う)。4〜5 段(フレーム駆動と studio)が本体で、ここだけ規模が大きい。6 段(同一プロセスの音)は任意
- **いちばん実害のある発見は混色**。mixbox の名前は `pigment` に閉じているが、差し替えは閉じていない(WGSL に mixbox の係数、作品ファイルに latent の生データ、下地に焼いた色)。§2.2

## 1. 現状の評価

### 1.1 全体

確認したこと:

- ドメイン 17 crate は wgpu / egui をリンクせず、規則は arch-check が強制している。この層の分け方に直す所は見当たらない
- 4 部品の境界に当たる crate は次の形になっている

| 部品 | いまの置き場 | 分離の度合い |
|---|---|---|
| UI | `app`(egui のウィジェット + アプリの中身の両方) | 分かれていない |
| 描画エンジン | `gpu` + `assets/shaders/` | crate は分かれているが、egui の仕組みの中で動く |
| 混色エンジン | `pigment` + `display.wgsl` の一部 + `gpu` の latent バッファ + `work` のブロブ | Rust の呼び出しだけ閉じている |
| 音 | `cue` → `music` → `synth` → `kasaneoto`、`cue-link` | プロセス境界で分かれている。依存の向きに余分がある |

### 1.2 UI

差し替え例「egui 以外の UI にする」で確かめた。

- `PaintApp`([crates/app/src/lib.rs](../../crates/app/src/lib.rs) 109 行〜)は約 60 フィールドで、ツール・筆・履歴・再生・保存・バックアップ・記録・合図と、egui の状態(モーダル・パネルの UI 状態)を1つに持つ。`impl PaintApp` は `ui/*.rs`・`lineselect.rs`・`cues.rs` に分かれているが、すべて同じ構造体のメソッド
- `apply_pointer_events`(943 行〜)が、ストローク → splat、筆の置き換え、ストローク記録、キャプチャ、線画の履歴、水彩の退避、合図を1つの関数で扱う。引数と座標は `egui::Rect` / `egui::Pos2`
- キャンバスは egui のレンダラの `callback_resources` に入っていて、`with_canvas`(878 行〜)などから `renderer.callback_resources.get_mut::<GpuCanvas>()` で引く。`lib.rs` だけで GPU に触る行が約 116、`egui` を含む行が 64
- 設定の保存は `eframe::Storage`(1871 行〜)

結論: UI を替えると `app` の 6.2k 行をほぼ書き直すことになる。ウィジェットでない部分(推定で lib.rs の 1200 行前後と ui/*.rs の一部)が egui の型と混ざっているのが原因。ドメインの規則は各 crate にあるので、混ざっているのは「規則」ではなく「つなぎ方」(どの順で何を呼ぶか)。

### 1.3 描画エンジン

差し替え例「別の UI から同じエンジンを使う」「流体ソルバを替える」「wgpu 以外にする」で確かめた。

- `gpu` の eframe 依存は薄い: wgpu の再エクスポート([crates/gpu/src/lib.rs](../../crates/gpu/src/lib.rs) 24 行)、`CallbackTrait` の実装2つ([callback.rs](../../crates/gpu/src/callback.rs) 27・306 行)、UI スクショ用の `ScreenshotWatcher`([hot_reload.rs](../../crates/gpu/src/hot_reload.rs))だけ。wgpu は `Cargo.lock` で 29.0.4 の1つ
- `GpuCanvas` の公開メソッドは約 50 個で、ほぼ全部が `&wgpu::Device` / `&wgpu::Queue` を引数に取る。`HeadlessCanvas`([headless.rs](../../crates/gpu/src/headless.rs))は Device / Queue を自分で持つ包みで、e2e・動画・記録の流し直しはこちらを使う。つまり「egui なしの入口」はすでにあり、アプリだけが別の入口(コールバック)を通っている
- フレームは egui の `prepare` の中で進む(`CanvasCallback::prepare` → `encode_frame`)。egui が UI を組み直したパスのコールバックを捨てるので、筆の置き換えをフレームに載せられない、という回避がすでに入っている(architecture.md §9)
- エンジンへの命令は2通りに書かれている: `GpuCanvas` のメソッドと、`journal::Op` / `Event`([crates/journal/src/lib.rs](../../crates/journal/src/lib.rs) 54 行〜)+ それをメソッドに振り分ける `apply_op`([journal_replay.rs](../../crates/gpu/src/journal_replay.rs))
- `gpu` → `store` は3か所(シェーダーの場所・スクショの場所・PNG 保存)、`gpu` → `replay` / `tool` は `HeadlessCanvas::play` と `WetTool::Paint.gpu_id()` だけ

結論:

- **別の UI から使う**: eframe を外し、フレームを自分で進められるようにすれば足りる。小さい
- **流体ソルバを替える**(Curtis → Stam): WGSL・`COMPUTE_SHADERS` 表・`encode_frame` の順・`SimParams` に閉じる。水テクスチャの形(水量・速度・マスク)を変えない限り、`gpu` の外に出ない。LBM のように状態のテクスチャが増える場合は、bind group(init.rs)・作品ファイルの湿レイヤー・混色皿の保存・スポイトの読み戻しまで届く。これは trait では隠せない(状態の形そのものが変わる)
- **wgpu 以外にする**: エンジンの実体は WGSL 1900 行と bind group で、差し替えは書き直しと同じ。継ぎ目を用意しても得るものがない

### 1.4 混色エンジン

差し替え例「mixbox をスペクトラル(WGM)か二定数 K-M に替える」で、Rust・WGSL・保存形式を順に追った。

Rust 側(確認):

- mixbox を呼ぶのは [crates/pigment/src/lib.rs](../../crates/pigment/src/lib.rs) の `Palette::pigment_latents` / `Palette::mix_rgb` / `global_latents` の3つ。呼ぶ側は `gpu`(uniform を作る)、`cue`(筆の色 → 合図)、`app`(筆のスウォッチ)
- `pigment` は顔料のデータ(`Pigment` / `Palette`、物性 ρ/ω/γ/μ)と色の計算を同じ crate に持つ。`Palette` は layers・replay・journal・work・gpu-wire・cue・store が使うので、**これらすべてと music・synth・kasaneoto が推移的に mixbox をリンクしている**(`cargo tree -p kasaneoto -i mixbox` で確認)
- latent の形は `pigment` の定数 `PIGMENT_LATENTS = 8` / `GLOBAL_LATENTS = 6` として公開され、[gpu-wire](../../crates/gpu-wire/src/lib.rs) 18 行の `LATENT_TOTAL = 6 + 9 × 8 = 78` を経て `gpu` と `work` に届く

WGSL 側(確認):

- 色に触れるシェーダーは [display.wgsl](../../assets/shaders/display.wgsl) だけ。流体のシェーダーは 4ch の濃度と物性だけを扱い、latent を読まない
- `mixbox_eval`(103〜139 行)は mixbox の多項式の係数をそのまま移したもので、CC BY-NC の表記がある。**mixbox 由来のものは `pigment` の外(assets/shaders)にもある**。arch-check の `ONLY_FROM` は Cargo の依存しか見ないので、これは検査に掛からない
- `render_conc(conc, z_base, z_base_res, pal)` の呼び出し側が `latents[0]`〜`latents[5]`(紙・白・黒)を直接渡す(164・191・192・329・340 行)。latent が vec4 の対で、紙・白・黒がその添字にある、という知識が混色関数の外に出ている
- 層間の KM 合成(`km_over_conc`)は「白地・黒地に置いた色」から R, T を出すだけで、混色モデルに依らない

保存形式(確認):

- 作品ファイルは latent の uniform を生のまま持つ([crates/work/src/lib.rs](../../crates/work/src/lib.rs) 28・101・139 行)。読込はブロブをそのまま GPU へ書く([persist.rs](../../crates/gpu/src/persist.rs) 275〜278 行)。長さは `LATENT_TOTAL × 4` と厳密に照合するので、latent の形を変えた時点で既存の作品が読めなくなる
- メタには `palette` と `layer_palettes`(RGB と物性)があり、こちらが正典(layers の 38 行のコメント)。ブロブはそこから作り直せる写し(推定: 乾かすとき `record_layer_palette` が live 枠の写しを書き、同時に Palette を clone するので一致するはず。往復テストで確かめる)
- 下地(`has_base`)は合成済みの色(透過率の積と KM 反射率)を焼いたテクスチャで、顔料の濃度は残っていない。**下地のある作品は、混色を替えても下地の部分だけ古いモデルの色のまま**。作り直す手段はない
- 制作過程の記録は `SetPalette(Palette)` / `BakeDry(Palette)` で Palette を持ち、latent を持たない。流体の計算は色を読まないので、混色を替えても記録の決定性(湿レイヤー・乾いた層の一致)は変わらない。変わるのは流し直した動画の色
- 顔料・パレットの JSON は RGB と物性だけ。スペクトラル系は RGB から分光反射率を起こせるので、形式は変えずに済む(二定数 K-M で実測の K, S を持ちたくなったら欄を足す)

結論: 差し替えで触るのは `pigment`・`gpu-wire`・`gpu`(バッファ寸法と prelude)・`work`(形式)・`display.wgsl`・クレジット表示。**「依存グラフで隔離」は Rust の呼び出しについてだけ成り立っている**。

### 1.5 音

差し替え例「合成を替える」「出力を替える」「同一プロセスで鳴らす」で確かめた。

- 流れは `Cue`(合図)→ `music::Band`(合図 → `Event` の列)→ `synth::Synth`(`Event` → 波形)→ cpal。継ぎ目が3つ(合図の JSON・`music::Event`・`Engine::fill(&mut [f32])`)あり、どれもデータで、差し替えやすい
- `cue` crate は合図の語彙(`Cue` / `CueTool` / `Hsv` / `BrushTone` / `DryAction`)と、描画側の追跡(`CueTracker` / `LayerInk` / `BrushTone::of` / `CueTool::of`)を同じ crate に持つ([crates/cue/src/lib.rs](../../crates/cue/src/lib.rs) 12〜16 行で brush・lineart・pigment・tool を引く)。music が使うのは語彙だけ(`BrushTone` / `Cue` / `CueTool` / `DryAction` / `Hsv`)なのに、music・synth は brush・lineart・layers・replay・tool・pigment・mixbox を推移的にリンクする
- `Engine`(Band + Synth + 受信箱)と cpal の出力は `kasaneoto` の bin の中の非公開モジュール([engine.rs](../../crates/kasaneoto/src/engine.rs)・output.rs)。同一プロセスで鳴らすには lib に出す必要がある
- 送る側は `app` の `CueOut`([cues.rs](../../crates/app/src/cues.rs))で、`self.cues.…` の呼び出しが lib.rs に 10、ui/canvas.rs に 4、ui/tools.rs に 3、ui/layers.rs に 1。送り先は `Option<cue_link::Sender>` の決め打ち

結論: 4 部品のうち、すでにいちばん分かれている。直すのは依存の向き(語彙を葉にする)と、送り先・`Engine` の置き場だけ。

### 1.6 記録の3系統

replay(生の入力点。パラメータを変えて描き比べる H5)・journal(エンジンへの命令列。仕上がりの再現)・capture(解析用の全部入り)は目的が別で、design.md §3.9 の理由は今も通る。統合しない。ただし3つとも `apply_pointer_events` の中で個別に呼ばれているので、studio を作る段で「中身が出すイベントを聞く側」に揃える(§4.2)。

## 2. 全体構成の案

| | A: 継ぎ目だけ直す | B: A + 中身を studio へ(推奨) | C: 4 部品を trait にして組み立てる |
|---|---|---|---|
| 内容 | `cue` の分割・`mix` の分離・`gpu` の eframe 外し。`app` は触らない | A に加えて、フレーム駆動をエンジンへ、`PaintApp` の egui でない部分を `studio` へ | `trait Engine` / `MixModel` / `AudioOut` / `Frontend` を定義し、ルートで実装を注入する |
| 混色・音・エンジンの差し替え | できる | できる | できる |
| UI の差し替え | 書き直し(現状と同じ) | ウィジェットと入力だけ書けば動く | 同左 |
| 規模 | 小(数日) | 中〜大(`app` の lib.rs の大半が動く) | 大。全メソッドが trait を通る |
| 試行錯誤の速度への影響 | なし | なし(パラメータ追加の定型作業は変わらない) | 悪化(メソッドを足すたびに trait・実装・偽物の3か所) |
| 弱点 | 要求の4つのうち UI が残る | `app` の移動中は e2e_ui だけが頼り | 実装が1つしかない trait が4つ。WGSL と状態テクスチャの形は trait で隠せないので、エンジンと混色では見かけだけの抽象になる |

B を推す理由:

- 要求は4部品とも差し替えやすいことで、A は UI を残す
- 差し替えを難しくしているのは「抽象がないこと」ではなく「境界の向こうの形が漏れていること」(egui の型、wgpu のハンドル、latent の添字、描画ドメインへの依存)。漏れは crate の境界と具象型で止められ、trait は要らない
- design.md §1「抽象化は必要になってから、必要な分だけ」と両立する。C はこの原則を捨てることになる

## 3. 継ぎ目の選び方

| 部品 | 継ぎ目 | 理由 | trait |
|---|---|---|---|
| UI ↔ 中身 | crate の境界と具象型(`studio::Studio`)。入力は egui に依らない値、出力はイベントの列 | UI が替わっても同じ中身を使うのが目的で、中身の実装は1つ。UI 側は「呼ぶ側」なので抽象は要らない | 置かない |
| 中身 ↔ 描画エンジン | crate の境界と具象型(`gpu::Canvas`)。命令は今のメソッド + `journal::Op` | wgpu 以外の実装は現実的でない。偽物を使ったテストも要らない(規則はドメイン crate で単体テスト済み、つなぎは e2e) | 置かない |
| ソルバ(エンジンの中) | WGSL のファイル + `COMPUTE_SHADERS` 表 + `encode_frame` | 今の形のまま。design.md §4「パス実行の trait 抽象化」は見直さない | 置かない |
| 混色 | Rust は crate の境界(`mix`)、WGSL はファイルの差し込み(`mix_<名前>.wgsl`)。両者の約束は「uniform の長さ」と「WGSL の関数1つ」 | 計算が CPU と GPU にまたがるので、片方だけの trait では閉じない。2つ目を作り始めた時点で `enum MixModel` にして実行時に切り替える(パイプラインの作り直しはホットリロードと同じ経路で済むので、描き比べができる) | 置かない(2つ目ができたら enum) |
| 音(合図) | 合図の語彙 `Cue`(データ)。送り先は関数1つ | すでにプロセス境界を越えている形。UDP・同一プロセス・ファイルへの記録のどれも「`Cue` を受け取る関数」で足りる | 置かない(`Box<dyn FnMut(&Cue)>`) |
| 音(合成・出力) | `music::Event`、`fill(&mut [f32])` | 今の形のまま | 置かない |

## 4. 推奨案(B)の構成

### 4.1 crate 一覧と依存の向き

変わる所だけ。ほかのドメイン crate は今のまま。

| crate | 層 | 変更 | 中身 |
|---|---|---|---|
| `pigment` | Domain | mixbox を外す | `Pigment` / `Palette` / 物性の uniform。外部依存は serde だけ |
| `mix` | Domain | 新規 | 色の計算。mixbox に依存する唯一の crate |
| `cue` | Domain | 語彙だけにする | `Cue` / `CueTool` / `Hsv` / `BrushTone` / `DryAction`。依存は serde だけ |
| `cue-track` | Domain | 新規(`cue` から分ける) | `CueTracker` / `LayerInk`、`Tool` → `CueTool` の対応 |
| `gpu-wire` / `work` | Format | latent の定数とブロブを外す | |
| `gpu` | Infra | eframe・store・replay への依存を外す | `Canvas`(Device / Queue を持つ)。wgpu に直接依存 |
| `oto` | Infra | 新規(`kasaneoto` から分ける。6 段) | `Engine`(Band + Synth)と cpal の出力 |
| `studio` | Infra | 新規(`app` から分ける) | egui なしのアプリの中身 |
| `app` | Infra | ウィジェットと入力だけにする | egui のパネル・`PointerSource`・`keys`・描画コールバック |

```
app ─→ studio, keymap, (egui / eframe)                  kasaneoto ─→ oto, cue-link, cue-track, mix, replay, store
studio ─→ gpu, video, store, cue-track, cue, mix, history, tool, layers, lineart, brush, canvas, replay, journal, work, …
gpu ─→ mix, gpu-wire, journal, work, layers, lineart, tool, paper, brush, canvas, params, pigment    (wgpu)
oto ─→ music, synth, cue        synth ─→ music ─→ cue        cue-link ─→ cue
cue-track ─→ cue, brush, layers, lineart, replay, tool      mix ─→ pigment   (mixbox)
```

arch-check の表の変更: `ONLY_FROM` を `mixbox → [mix]`、`eframe → [app, kasaneiro]`、`cpal → [oto]`、`wgpu → [gpu, video, studio, app, kasaneiro]` に。`studio` に `NEVER`(egui / eframe / winit をリンクしない)を足す。`mixbox` という語が `crates/mix` と `mix_mixbox.wgsl` とクレジット表示の外に出ていないことをソースの検査に足す。

小さい crate の統合は検討して見送る(geom を canvas へ、clock を params へ、cue-link を cue へ、など)。ビルド時間は変わらず、得るのは表が数行短くなることだけで、層の違い(cue-link は `std::net` を使うので Infra)を崩すものもある。`gpu` の名前も変えない(ドキュメントとテストの書き換えに見合わない)。

### 4.2 公開境界の概形

混色(`mix`):

```rust
pub const MODEL: &str = "mixbox";            // 作品のメタに残す名前
pub const SHADER: &str = "mix_mixbox.wgsl";  // display.wgsl の前に連結するファイル
pub const GLOBAL_VEC4S: usize = 6;           // 紙・白・黒
pub const PIGMENT_VEC4S: usize = 8;          // パレット1枠ぶん
pub fn global_data() -> [[f32; 4]; GLOBAL_VEC4S];
pub fn palette_data(palette: &Palette) -> [[f32; 4]; PIGMENT_VEC4S];
pub fn mix_rgb(palette: &Palette, amounts: &[f32; PIGMENT_COUNT]) -> Option<[u8; 3]>;
```

```wgsl
// mix_mixbox.wgsl が満たす約束(binding 4 の宣言もこのファイルが持つ)
const GROUND_PAPER: u32 = 0u;  const GROUND_WHITE: u32 = 1u;  const GROUND_BLACK: u32 = 2u;
fn mix_color(conc: vec4f, ground: u32, pal: u32) -> vec3f   // sRGB 0..1
```

- display.wgsl は `mix_color` だけを呼び、`latents[…]` に触れない。連結は display だけ4段(prelude + common + mix + display)。`LIVE_PALETTE` と枠の数は `gpu` が決めて prelude で渡す(混色モデルに依らない)
- 同時に扱う顔料が 4 つ(vec4)という前提は、流体・筆・保存の全部に通っているので継ぎ目にしない(design.md §4 の先送りのまま)

描画エンジン(`gpu`):

```rust
pub struct Canvas { /* GpuCanvas + Device + Queue */ }
pub struct Frame { pub params: SimParams, pub splats: Vec<Splat>, pub sim_steps: u32,
                   pub line_target: Option<LineLayer>, pub brush: BrushFrame }
impl Canvas {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, spec: CanvasSpec, opts: CanvasOptions) -> Result<Self, String>;
    pub fn step(&mut self, frame: &Frame);                       // encode_frame + submit。記録に載る
    pub fn apply(&mut self, op: &journal::Op) -> Result<(), String>;
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, view: &ViewUniform);
    // 今のメソッド(bake_dry / rasterize_line / set_brush / snapshot / export_image / export_state …)は
    // device / queue の引数を落として残す
}
```

- `HeadlessCanvas` は `Canvas` と同じものになる(今の包みを本体に寄せる)。テストの入口は名前を保つ
- `CanvasOptions` はシェーダーの場所・表示先のフォーマット・筆のバッファを共有する相手(混色皿)を持つ。`store` への依存はここで切れる
- `journal::Op` と `Canvas` のメソッドの二重の定義は残す。メソッドは戻り値の型が欲しく、`Op` は記録の形式として要る。`apply` を公開の正規の入口にして、流し直し以外(別の UI・スクリプト)からも命令列で動かせるようにする

中身(`studio`):

```rust
pub struct Studio { /* ToolState・StrokeState・History・筆・View・Palette・SimClock・再生・保存の状態・Canvas 2枚 */ }
pub struct Pointer { pub phase: Phase, pub uv: [f32; 2], pub inside: bool, pub pressure: f32 }  // キャンバス枠の中の 0..1
pub enum Event { StrokeBegan { .. }, StrokeMoved { .. }, StrokeEnded, Dried(DryAction), LayersChanged,
                 BrushChanged, WorkLoaded, CanvasRecreated(CanvasSpec), Status(String) }
impl Studio {
    pub fn new(gpu: GpuHandles, saved: Saved, opts: Options) -> Self;
    pub fn frame(&mut self, dt: f32, main: &[Pointer], mixpad: &[Pointer]);  // 時計 → 再生 → splat → Canvas::step
    pub fn canvas(&self) -> &Arc<Mutex<Canvas>>;                             // UI が draw を呼ぶため
    pub fn undo(&mut self); pub fn redo(&mut self); pub fn dry(&mut self, action: DryAction) -> Result<(), String>;
    pub fn params_mut(&mut self) -> &mut SimParams;                          // スライダーはここへ直接
    pub fn tools(&self) -> &ToolState; pub fn edit_tools(&mut self, f: impl FnOnce(&mut ToolState));
    pub fn set_cue_sink(&mut self, sink: Option<Box<dyn FnMut(&Cue) + Send>>);
    pub fn saved(&self) -> Saved;                                            // eframe::Storage へ書くのは app
}
```

- 合図・ストローク記録・キャプチャは `Event` を聞く側として `studio` の中に置く(`apply_pointer_events` から個別の呼び出しが消える)。合図を app でなく中身で拾うので、別の UI でも音が付く
- 規則は今までどおりドメイン crate に置く。`studio` に置くのは「どの順で何を呼ぶか」だけ

音(`oto`、6 段):

```rust
pub struct Engine { .. }                       // 今の kasaneoto::engine
impl Engine { pub fn new(settings: MusicSettings) -> (Self, Inbox); pub fn fill(&mut self, out: &mut [f32]); }
pub fn play(engine: Engine, opts: OutputOptions) -> Result<Playing, String>;   // cpal。今の output.rs
```

同一プロセスで鳴らすときは `studio.set_cue_sink` に `Inbox` へ送るクロージャを渡す。UDP のときは `cue_link::Sender::send` を渡す。

## 5. 守るものへの影響

| 対象 | 影響 |
|---|---|
| ホットリロード(H1) | 変わらない。`mix_mixbox.wgsl` は同じディレクトリなので監視に入る。エラーの行番号補正は display だけ前置きの行数が増える(`rebuild_pipelines` の `prefix_lines` をシェーダーごとに持つ) |
| `SimParams` の定型作業(H2) | 変わらない。スライダーは `studio.params_mut()` に直接つなぐ。`sim_params_layout` テストもそのまま |
| journal の決定性 | 1〜3・5 段は命令列を変えない。4 段(`step`)は submit の単位が変わるが、同じパスを同じ順で積む(推定。e2e_journal と e2e_ui の流し直しの検査で確かめる)。混色の差し替えは湿レイヤー・乾いた層の一致に影響しない |
| 作品ファイル | 既存の `KSN1` は読めるまま。メタに `latent_blob`(省略時 true)と `mix_model`(省略時 "mixbox")を足し、新しく書くファイルはブロブを持たない(design.md §3.9 の「省略時既定値で表し、識別子を上げない」に沿う)。読込は latent をメタのパレットから作り直す。古いビルドでは新しいファイルを読めない |
| presets / palettes / pigments / strokes / music の JSON | 変わらない |
| 混色皿(`mixpad.bin`)・eframe の保存先 | 変わらない(キーと形式を保つ) |
| Web 版 | `cfg(target_arch = "wasm32")` の分岐は crate ごとそのまま移る。各段で `mise run web:build` を通す。同期の読み戻しが失敗する点は変わらない。6 段をやれば Web でも音を鳴らす道ができる(UDP は使えないので同一プロセスだけ) |
| e2e_watercolor / e2e_journal / perf_bench | `HeadlessCanvas` の名前と公開メソッドを保てば変更なし |
| e2e_ui | AccessKit の名前で引くので、ウィジェットを動かさなければ通る。`debug_journal` の入口だけ `studio` へ移る。4〜5 段の回帰検知はこれが頼り |
| shader_compile / arch-check | 連結の段と表(`NON_COMPUTE_SHADERS`・`CRATES`・`ONLY_FROM`)を更新 |

見直す design.md の記述:

- §1「crate 分割・include 機構は再検討トリガーが来るまでやらない」: 今回の要求がそのトリガー。原則は変えず、trait を置かないことで守る
- §3.1「mixbox に依存するのは `crates/pigment` だけ」「差し替える範囲がこの crate に閉じる」: `crates/mix` と `mix_mixbox.wgsl` に書き換える。現状の記述は WGSL と作品ファイルについて成り立っていない
- §3.4「mixbox の呼び出しが CPU の1か所に閉じる」: 同上
- §3.9「作品ファイル」: latent のブロブを外すこと、下地は焼いた時点の混色のままであること
- §3.11「合図はジャーナルからではなく app で拾う」: 「studio で拾う」に。ジャーナルから拾わない理由は変わらない
- §4「混色ライブラリ」: 隔離先の書き換え。「WGSL の include 機構一般化」: 一般化はしない。display に1段足すだけ、と書き換える。「GpuCanvas の全面再設計」: 再設計はしない。Device / Queue を持たせ、eframe を外すだけ、と書き換える。「パス実行の trait 抽象化」「Web 版」「同時顔料数」: 変えない

## 6. 進め方

各段は単独でマージでき、終わった時点でビルドとテストが通る。共通の確認は `mise run lint` と `mise run test:quick`、GPU のある手元で `mise run test:e2e`、`mise run web:build`。ドキュメント(architecture.md §2・design.md・arch-check の表)は各段のコミットで更新する。

| 段 | 範囲 | 触る crate | 完了条件 | 確認 | リスク | やめどき |
|---|---|---|---|---|---|---|
| 1 | `cue` を語彙だけにし、追跡を `cue-track` へ | cue, cue-track(新), music, synth, cue-link, kasaneoto, app, arch-check | `cargo tree -p synth` に brush / lineart / pigment / mixbox が出ない。合図の JSON が変わらない | test:quick(cue-link の往復・kasaneoto の同梱記録)。`mise run oto -- --render` の WAV が前後で一致 | 小。`impl From<WetTool> for CueTool` は孤児規則で関数に変わる | なし(やり切れる大きさ) |
| 2a | `pigment` から `mix` を分け、latent の定数を `mix` へ | pigment, mix(新), gpu, gpu-wire, cue-track, app, kasaneoto, arch-check | `ONLY_FROM` が `mixbox → [mix]`。layers / work / journal / replay が mixbox をリンクしない | test:quick、e2e_watercolor(色の帯が変わらない) | 小 | なし |
| 2b | WGSL の混色を `mix_mixbox.wgsl` へ。display は `mix_color` だけを呼ぶ | assets/shaders, gpu(連結・行番号補正), tests/shader_compile, arch-check | display.wgsl に `latents` と `mixbox` の語がない。書き出し画像が前後でビット一致 | e2e_watercolor、`export_image` の前後比較、わざと壊した mix ファイルでエラー表示と行番号を目視 | 小〜中。`ground` の分岐で発色がわずかに変わる可能性(式は同じなので一致するはず。推定) | ビット一致しない原因が分岐の書き方で消せないとき、目で見て同じなら閾値で受ける |
| 2c | 作品ファイルから latent のブロブを外す。`mix_model` を残す | work, gpu-wire, gpu(persist), store | 2b までのビルドで保存した作品(下地あり・なし)を開いて同じ絵。新しいファイルにブロブがない | work の単体テスト(旧形式の読込を足す)、e2e_watercolor の作品の往復、手元の works/ を数枚開く | 中。ブロブとメタのパレットが食い違う作品があれば色が変わる(§1.4 の推定が外れた場合) | 食い違う作品が見つかったら、旧形式のファイルだけブロブを使い続ける |
| 3 | `gpu` から eframe・store・replay を外す。`Canvas` が Device / Queue を持つ。`CallbackTrait` と `ScreenshotWatcher` を app へ | gpu, app, video, ルート, tests/common, arch-check | `ONLY_FROM` が `eframe → [app, kasaneiro]`。`cargo tree -p gpu` に egui が出ない | 全 e2e、perf_bench(前後の表を比べる) | 中。wgpu の版を egui-wgpu と手で揃える必要がある(ずれると型が合わずコンパイルで分かる)。app の約 130 か所の呼び出しが機械的に変わる | なし(機械的) |
| 4 | フレームを `prepare` から出し、`Canvas::step` で進める。コールバックは `draw` だけ | gpu, app | 筆の置き換えの回避(フレーム外の `write_buffer`)が要らなくなる。e2e_ui が通る | e2e_ui 全部(特に記録の流し直しと実キャンバスの一致・混色皿と本体の筆の共有)、perf_bench、実機で描いて遅れを見る | 中〜大。submit が egui と別になり、フレーム時間と入力の遅れが変わりうる。混色皿と本体の順序(architecture.md §9 の読み戻しの取り合い)を保つ必要がある | フレーム時間が目に見えて延びる、または筆の読み戻しの順序が保てないとき。その場合は `prepare` 駆動のまま、`Studio` が `Frame` を返して UI が渡す形にする(UI の差し替えの手間が少し増えるだけ) |
| 5a | `studio` を作り、UI を持たない状態と操作を移す(筆の同期と置き換え・Undo / Redo・乾燥・レイヤー操作・スポイト) | studio(新), app, arch-check | `studio` が egui をリンクしない。app の該当メソッドが1行の呼び出しになる | e2e_ui | 中 | 移した後の app 側が元より読みにくいとき、移す単位を見直す |
| 5b | ポインタ → splat と再生(`apply_pointer_events`・`hold_still`・`advance_clock`・混色皿)を `Studio::frame` へ。合図・ストローク記録・キャプチャを `Event` を聞く側に | studio, app | `apply_pointer_events` が app から消える。`self.cues.…` が app にない | e2e_ui(`pen_undo_redo_restores_same_lines` を含む)、`mise run replay:capture`、`mise run oto` で描いて音が同じ | 大。ライブ描画と引き直しの一致・記録の前提(GPU の完了待ちの順)を崩しやすい | e2e_ui が1日で戻らないとき、5a で止める(UI の差し替えは半分まで) |
| 5c | 作品の保存・読込・バックアップ・記録の開始と再開・動画・キャンバスの作り直しを移す。`eframe::Storage` は `Saved` の値で受け渡す | studio, app | `app/src/lib.rs` が起動・フレームの組み立て・ショートカットだけ(目安 400 行以下)。egui を使わない最小の起動(ウィンドウなしで `Studio::frame` を回すテスト)が通る | 全 e2e、作品を保存して開き直す、バックアップからの復元 | 中 | なし |
| 6(任意) | `Engine` と出力を `oto` へ。`studio` の送り先に同一プロセスを足す | oto(新), kasaneoto, studio, app | かさねいろ単体で音が出る設定がある。`mise run oto` は今のまま動く | kasaneoto のテスト、聴いて確かめる | 小。同一プロセスでは描画が重いとき拍が揺れうる(design.md §3.11 が別プロセスにした理由)。音声のスレッドは cpal が別に持つので影響は小さいはず(推定) | 揺れが聞こえたら既定は別プロセスのままにする |

順序の理由: 1・2 は小さく、3 以降を待たない。2a は 1 で作る `cue-track` の依存を書き換えるので 1 の後。3 は 4・5 の前提。5 は 4 の結果(誰がフレームを進めるか)で形が決まるので後。1〜3 で止めても案 A として成り立つ。

## 7. やらないこと

- **`trait Engine` / `trait MixModel` / `trait Frontend`**: 実装が1つで、テスト用の偽物も使わない(規則はドメイン crate、つなぎは e2e で見る)。エンジンと混色は WGSL と状態テクスチャの形が実体なので、Rust の trait では差し替えの手間が減らない
- **wgpu 以外のバックエンドへの備え**: 書き直しと同じで、継ぎ目を置いても減らない
- **流体ソルバ用の汎用のパス記述**: 今の表 + `encode_frame` で足りる。Stam や LBM を試すときに、その差分で必要な分だけ動かす
- **顔料数(4ch)の一般化**: design.md §4 の先送りのまま
- **記録の3系統の統合**: 目的が別(§1.6)
- **小さい crate の統合・`gpu` の改名**: 得るものが少ない(§4.1)
- **混色の2つ目の実装**: 今回は継ぎ目まで。実装は商用化を考えるとき(design.md §4)
- **既存の作品の下地の色の作り直し**: 濃度が残っていないのでできない

## 8. 決めてもらう点

1. **UI の差し替えをどこまでやるか**(4〜5 段)。推奨: 1〜3 段を先に済ませ、その時点で 4 段に進むかを決める。iPad 向けに入力と操作を作り直す話([2026-12-23-ipad-support.md](2026-12-23-ipad-support.md))が egui のままで済むなら、5 段の価値は「`PaintApp` が読みやすくなる」ことが主になる
2. **作品ファイルの互換**。推奨: 既存の作品は読めるまま、新しく書く分から latent のブロブを外す。古いビルドでは新しいファイルを読めなくなる。下地のある作品は、将来混色を替えても下地だけ今の色のまま残る
3. **同一プロセスの音(6 段)を今やるか**。推奨: 送り先を関数にするところ(5b)まで。`oto` への切り出しは Web 版や単体配布で音が欲しくなってから

## 9. 確かめられなかったこと

- ビルド・テスト・GPU での動作(この検討では回していない)
- 4 段でフレーム時間と入力の遅れがどう変わるか
- 作品ファイルの latent のブロブが、メタのパレットから作り直した値と常に一致するか(コードの読みでは一致する)
- 2b で `mix_color` に `ground` の分岐を入れたとき、書き出しがビット単位で一致するか
- `app` から `studio` へ移る行数(1200 行前後は lib.rs の関数の一覧からの見積もり。ui/*.rs の中の操作は数えていない)
- egui-wgpu が要求する wgpu の版と、直接依存にしたときの feature の揃え方
