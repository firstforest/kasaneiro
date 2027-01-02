# アーキテクチャ

実装の構造のリファレンス(モジュール・GPU リソース・パス順序・シェーダー・データの流れ)。**「どうなっているか」の正典**で、「なぜそうしたか」は [design.md](design.md)、要件は [requirements.md](requirements.md)、パラメータの意味は [parameters.md](parameters.md)、現在地は [status.md](status.md) を参照。

最終更新: 2026-12-23

## 1. 技術スタック

| 役割 | 選択 |
|---|---|
| GPU | wgpu(WGSL compute + render) |
| ウィンドウ / 入力 | winit(eframe 経由) |
| UI | egui / eframe / egui-wgpu(`CallbackTrait` でキャンバス描画) |
| 混色 | mixbox(依存は `crates/mix` と `mix_mixbox.wgsl` だけ) |
| ホットリロード | notify(ファイル監視) |
| シリアライズ | serde + serde_json(プリセット・パレット・色・ストローク記録・作品メタ) |
| 画像 | png(作品の PNG 書き出し。印刷の解像度 pHYs を書く)/ image(検査・キャプチャ・UI スクショの PNG) |
| 動画 | 外部の ffmpeg(子プロセス。生 RGBA を stdin に流して MP4 にする。クレート依存なし)。Web 版はブラウザの WebCodecs(H.264)+ 自前の MP4 の入れ物(mp4 crate) |
| 音(かさねおと) | cpal(音声の出力。依存は `crates/kasaneoto` だけ)/ hound(WAV の書き出し)。合成は自前 |
| 配布ビルド | include_dir(feature `embed-assets` のときと、Web 版) |
| Web 版(試作) | `wasm32-unknown-unknown` + eframe の WebRunner(WebGPU のみ)/ trunk(ビルド)/ wasm-bindgen-futures |
| テスト | naga(WGSL 検証)/ egui_kittest(UI の e2e) |

依存バージョンは egui を起点にロックステップで固定する([design.md](design.md) §3.1)。Rust は mise 管理(`mise exec -- cargo run`)。

## 2. モジュール構成

workspace = 仕様の概念ごとのドメイン crate(wgpu / egui をリンクしない)+ GPU ワイヤ形式・保存・GPU・動画・UI の crate + 起動だけのルート kasaneiro crate。分け方の理由は [design.md](design.md) §3.1。

```
kasaneiro/                (workspace ルート = kasaneiro crate(lib + bin)。[profile.*] もここ)
├─ Cargo.toml             [workspace] + [package] kasaneiro(起動と、テストが部品を引く入口だけ)
├─ src/
│  ├─ main.rs             eframe 起動(app::PaintApp を走らせるだけ。wasm32 では canvas#kasaneiro へ WebRunner で起動)
│  └─ lib.rs              app / gpu / video / store::assets / gpu::headless の再エクスポート(tests/ が使う)
├─ crates/
│  │  ── ドメイン(仕様の概念。wgpu / egui なし) ──
│  ├─ km/                 Kubelka-Munk 純関数の CPU 参照実装(依存ゼロ)
│  ├─ pigment/            Pigment / Palette(ランタイム4スロット)・物性 uniform
│  ├─ mix/                混色エンジンの CPU 側(いまは mixbox): GPU へ渡す色のデータ・筆の表示色・WGSL 側のファイル名
│  ├─ geom/               Vec2 / Rect(画面とキャンバスの座標計算)
│  ├─ lasso/              投げ縄で囲んだ線(Lasso。点を溜めて、頂点を減らした輪郭にする)
│  ├─ params/             SimParams(調整パラメータの唯一の置き場)と、筆の幾何の定数(SPLAT_SPACING / CHORD_MAX / SAT_RATIO など)
│  ├─ canvas/             CanvasSpec / CANVAS_PRESETS(シミュ格子とレンダ格子)・View(拡大・パン・回転と画面⇄テクセルの写像)
│  ├─ brush/              Splat・ストローク → splat 列(StrokeState。水彩の1ストローク WetStroke)・清書ペンの手ぶれ補正(LineSmoother)・
│  │                      筆の中身 load::BrushLoad(穂先と腹の2室。取る・浸す・拭う・洗う)・BrushFrame / BrushClock
│  ├─ paper/              紙テクスチャの CPU 生成(紙ハイト = 値ノイズ4成分、混ざりムラの場2枚 = グラディエントノイズ)
│  ├─ clock/              SimClock(フレームの経過時間 → 固定刻みの数)・WaterLevel・Rush(水位まで早送りの刻み数)
│  ├─ timer/              Countdown(残り時間・超過の表示・一時停止)。絵の具の時間とは独立
│  ├─ timelapse/          制作過程の動画のコマ割り(長さ・倍速・待ち時間の短縮 → 撮るステップ)。Outline → Plan → Shutter
│  ├─ mp4/                圧縮済みの H.264 のコマを MP4 に入れるときの先頭部分(ftyp + moov + mdat のヘッダ)を組む。Web 版が使う
│  ├─ keymap/             キー・マウスの割り当ての表(Action ↔ Chord の SECTIONS。修飾キーの一致規則と表示の文字もここ)
│  ├─ usage/              使い方のログ: 出来事の型 Event / Entry・続きものを1件にまとめる Recorder・部品の名前から
│  │                      ユーザーの付けた名前を落とす op_name(キーと同じ操作のボタンは Action の名前にそろえる)・集計 report
│  ├─ lineart/            LineLayer(鉛筆・ペン・ハイライト)・LineTransform(範囲の変形)・
│  │                      history(線画の多段 Undo/Redo・線画の1ストローク LineStroke・引き直しの splat 列 stroke_splats)・select(範囲選択の状態機械)
│  ├─ layers/             LayerStack(乾いた層の重ね順・表示・濃度倍率・層ごとパレット・下地。統合と削除の詰め直し SlotMoves)
│  ├─ tool/               Tool = Wet / Raster / Select の階層 enum・ToolState(描画先レイヤーと選択中ツール、E の一時消しゴム、
│  │                      SimParams のツール欄への写し)
│  ├─ history/            History(水彩1段・線画多段を1本の操作順で持つ統一 Undo)
│  ├─ document/           Document(開いている作品の名前・未保存の印・自動バックアップの要否・Web 版の自動保存の時機)
│  ├─ replay/             ストローク記録・再生(Recorder / Player / Recording、記録時パレット同梱の StoredRecording)
│  ├─ script/             台本(筆の動きを並べた JSON)の形 Script / Step・書き間違いの検査・下描きの縮小・通る点 → 1刻みごとの点
│  ├─ cue/                かさねおとへ送る合図の型 Cue(語彙だけ。描く側のドメインを知らない)
│  ├─ cue-track/          描く操作を追って、いつ何を送るかを決める CueTracker(間引き・速さ・位置の正規化)と LayerInk
│  ├─ music/              演奏: Band(合図 → 和音と拍に乗った音の列)・譜面の読み方 phrase・層の声 weave・設定 MusicSettings
│  ├─ synth/              合成: Synth(音の列 → ステレオの波形。電子ピアノ・硝子・鐘・低音・打楽器・鳴り続ける和音・こだま・残響)
│  │  ── 形式と保存 ──
│  ├─ gpu-wire/           GPU に送る Pod 型(SplatHeader / LineDispatch / LayerUniform / ViewUniform / BrushState)と
│  │                      パレット枠・下地スライスの定数。bytemuck だけで wgpu なし
│  ├─ work/               作品 WorkFile / WorkTextures と works/*.kasane の encode / decode(fs に触れない)
│  ├─ journal/            制作過程の記録(GpuCanvas に届いた命令の列)の書き手 Journal・レコードの読み出し(fs と wgpu に触れない)
│  ├─ store/              基準ディレクトリ(assets::base_dir)・配布ビルドの既定 JSON 書き出し・保存名の正規化・アトミック書き込み・
│  │                      presets / palettes / pigments / strokes / works の各ストア・書き出し PNG(export。pHYs を添える)
│  │                      backup = 自動バックアップ works/backup/(1世代)/ journals = 作品に入らない制作過程の記録と起点の作品 works/rec/
│  │                      usage = 使い方のログ usage/*.jsonl と印の画像 usage/shots/
│  │  ── 音 ──
│  ├─ cue-link/           合図の JSON と UDP の送受信(Sender / Receiver)
│  ├─ kasaneoto/          かさねおと(bin): 待ち受け・記録の再生・WAV の書き出し・設定のホットリロード・音声の出力
│  ├─ usage-report/       使い方のログの集計(bin): usage/*.jsonl → target/usage-report.md(mise run ui:usage)
│  ├─ test-engine/        描画エンジンのテスト(GPU 必須)。lib = テストの共通部品(テスト用 wgpu・記録の組み立て・色の指標)
│  │  └─ tests/           engine_watercolor = headless でストローク再生 → 3要件を色の指標で判定 / engine_journal = 同じ入力の2枚がビット単位で一致
│  ├─ test-studio/        studio・draw・video のテスト(GPU 必須。画面なし)
│  │  └─ tests/           studio_operations = Studio を操作 / studio_draw = 台本を描く / studio_video = MP4 に書き出す(ffmpeg が無ければ飛ばす)
│  ├─ test-changed/       origin/main からの差分と crate の依存から、回すテストを選ぶ(bin。mise run test:changed)
│  │  ── GPU と UI ──
│  ├─ gpu/                描画エンジン GpuCanvas(egui を知らない。Device / Queue は作るときに受け取って持つ)
│  │  └─ src/
│  │     ├─ lib.rs        型定義(GpuCanvas / Pipelines)・COMPUTE_SHADERS 表・
│  │     │                clear / apply_layers / bake_dry / fast_dry / rewet / rebuild_pipelines
│  │     ├─ init.rs       GpuCanvas::new / with_brush(テクスチャ・バッファ・bind group の生成。with_brush は筆のバッファを共有)
│  │     ├─ frame.rs      Frame(1フレーム分の入力)と step(encode_frame を積んで submit。splat かステップが多ければ submit を分ける)・encode_frame(パス実行順の正典)・draw
│  │     ├─ brush.rs      GpuBrush(塗る筆の中身の GPU バッファ・受け渡しの集計・CPU への非同期読み戻しと完了待ち)
│  │     ├─ snapshot.rs   export_image(PNG 書き出し。レンダ格子)/ snapshot(動画・「色をつくる」のスポイト・検査用。
│  │     │                シミュ格子)/ show_through(表示の uniform だけ書き直す)/ read_wet_sample(筆へのスポイト用に湿レイヤーの水位と浮遊+沈着を小さな窓で読み戻す)/
│  │     │                render_offscreen(表示の計測用)
│  │     ├─ persist.rs    export_state / import_state(作品の GPU 読み戻し / 書き戻し)/
│  │     │                pingpong_mismatch(ping-pong の2枚の食い違いを数える検査用)
│  │     ├─ readback.rs   Readback(読み戻しの要求と受け取りを分ける。待つ wait / 後のフレームで受け取る poll)
│  │     ├─ journal_replay.rs  制作過程の記録を HeadlessCanvas か画面のキャンバスへ流し直す Replay
│  │     ├─ prelude.rs    Rust と WGSL で共有する定数と、それを WGSL の const にする shader_prelude
│  │     ├─ shader_error.rs  WGSL の連結(ShaderSource)と、コンパイルエラーの行を元のファイルへ戻す規則
│  │     ├─ hot_reload.rs WGSL ファイル監視
│  │     └─ headless.rs   ウィンドウなしの GPU 駆動(HeadlessCanvas: step → snapshot / export_image。
│  │                      作品ファイルの encode / 読込も同じ経路で持つ)
│  ├─ video/              動画書き出し(HeadlessCanvas で再生 → snapshot → ffmpeg)。ストローク記録のリプレイと、
│  │                      制作過程の記録の早回し。VideoJob = 別スレッド実行・取り消し。progress.rs = 進捗と残り時間の見積もり
│  ├─ arch-check/         crate 構成の検査とコードの規則の検査(tests/architecture.rs の CRATES 表が依存の向きの正典)
│  ├─ studio/             画面を持たないアプリの中身。Studio = キャンバス2枚・ツール・パレット・筆・履歴・保存の状態と、それを変える操作
│  │  └─ src/
│  │     ├─ lib.rs        Studio・Event(操作の結果)・step・パレット・ツールとレイヤーの選択・全部消す・キャンバスの作り直し
│  │     ├─ undo.rs       元に戻す・やり直し(線画の引き直し)
│  │     ├─ drying.rs     乾かす・にじみを止める・全体を濡らす
│  │     ├─ flood.rs      投げ縄で囲んだ所の水張り
│  │     ├─ layer_stack.rs  レイヤーのクリアと、乾いた層の並べ替え・表示・濃さ・削除・統合
│  │     ├─ selection.rs  線画の範囲選択の操作とプレビュー
│  │     ├─ brush_load.rs 筆の中身の同期・置き換え・自動補充
│  │     ├─ eyedropper.rs スポイト
│  │     ├─ stroke.rs     ストロークの始め・途中・終わりに履歴と合図へ伝えること
│  │     ├─ cues.rs       CueOut(描く操作を合図にして送る)
│  │     ├─ files.rs      作品・画像・制作過程の記録・混色皿の出し入れ(ファイルには触れない)
│  │     └─ filming.rs    画面のキャンバスで記録を流し直してコマを撮り、終わったら絵を戻す(Web 版の動画)
│  ├─ draw/               台本どおりに Studio を動かす(lib + bin。mise run draw): Performer・GPU の用意・画像と作品の書き出し
│  └─ app/                PaintApp と egui UI
│     └─ src/
│        ├─ lib.rs        PaintApp の状態・ライフサイクル・ポインタ → splat・App::ui / save
│        ├─ callback.rs   DrawCallback(egui の paint から gpu の draw を呼ぶ)
│        ├─ shot_request.rs  UI スクショ要求の監視
│        ├─ input.rs      PointerSource trait(MouseSource / PenSource = egui Touch)
│        ├─ quick_input.rs  左端のショートカットに触れた指を egui から外し、キー入力へ変える egui の Plugin
│        ├─ usage_log.rs  使い方のログ: フレームの頭でキー、最後に egui の OutputEvent と状態の変化を usage::Recorder へ渡す。F2 の印
│        ├─ keys.rs       keymap の割り当てを egui の入力と照らす(pressed / pressed_once / held / held_chord / mouse_mods)。画面のボタンからのキー入力も作る(type_quick_key)
│        ├─ capture.rs    解析用キャプチャ(--capture): 保存先・ログの二重出力・起動直後からの記録・終了時の書き出し
│        ├─ mixpad_store.rs  混色皿の中身 ⇄ eframe の保存先の mixpad.bin
│        ├─ file_dialog.rs   OS 標準のファイル選択(rfd)と、最初に出すフォルダ
│        ├─ native_files.rs  選んだファイルへの作品・PNG・制作過程の動画の出し入れ
│        ├─ web_files.rs     Web 版の作品と PNG のダウンロード・作品のファイル選択
│        ├─ web_draft.rs     Web 版の描きかけの絵の自動保存と復元(進める手順と画面)
│        ├─ web_storage.rs   OPFS への読み書き・タブどうしの排他・開くときに要る覚え書き
│        ├─ web_video.rs     Web 版の制作過程の動画(進める手順・GPU に頼む量の加減・進み具合の画面)
│        ├─ web_codecs.rs    WebCodecs の呼び出しと、圧縮したコマを MP4 の Blob にまとめる Movie
│        ├─ web_awake.rs     動画を書き出している間、端末の画面を消さない
│        ├─ lineselect.rs 線画の範囲選択の画面側(枠と取っ手のヒットテスト・カーソル・描画・ボタン)
│        ├─ lasso.rs      水張りの画面側(囲む入力と、囲んでいる線の描画)
│        └─ ui/           パネルごとに impl PaintApp を分割
│           ├─ mod.rs     UI 状態(PresetUi / WorkUi / PaletteUi / ReplayUi)+ 共通部品(NamedStore・confirm_modal・ツール/色見本/危険な操作のボタン)
│           ├─ tools.rs   乾燥ボタン・開発モード切替と、アクティブレイヤーごとのツールパネル
│           ├─ palette.rs 色ライブラリ+パレット、「色をつくる」モーダル
│           ├─ layers.rs  左パネル上部のレイヤースタック(選択・可視性・並べ替え・合成方式)
│           ├─ tuning.rs  調整・診断・シミュ制御(開発モード時のみ)
│           ├─ panels.rs  表示 / 記録再生 / シェーダー状態 / ステータスバー(パネルを隠している間は重ねて出す)
│           ├─ quick_bar.rs  左端のショートカット(ボタンと太さ)
│           ├─ timelapse.rs  「制作過程の動画」の画面(長さか速さ・待ち時間の短縮)
│           ├─ timer.rs      メニューバー右端のタイマー
│           ├─ video_export.rs  メニューバーの動画の書き出しの進み具合と、書き終わりの知らせ
│           ├─ file_menu.rs  メニューバー(ファイル・表示・ヘルプ)とそのモーダル(操作説明は keymap の表を描く)
│           ├─ mixpad.rs  右パネルの混色皿(皿のストローク・スポイト・洗う)
│           ├─ brush_cursor.rs カーソルの輪と、筆の色・残りの水の帯(キャンバスと混色皿で共用)
│           ├─ brush_gauge.rs 色ボタンの上に出す筆の中身(色の見本・色ごとの量・残りの水)
│           └─ canvas.rs  キャンバス描画・エラーオーバーレイ
├─ tests/
│  ├─ shader_compile.rs     全シェーダーをプレリュード付きで naga 検証
│  ├─ sim_params_layout.rs  SimParams の Rust 定義と common.wgsl の struct の一致検査
│  ├─ ui.rs                 GPU なしで PaintApp を実入力で操作 → エンジンへ渡した命令と UI 状態を判定
│  ├─ e2e.rs                画面の操作から本物の絵までの、最低限の通しの確認
│  ├─ screen/mod.rs         ui と e2e が共用する画面の操作(ドラッグ・ペン・ボタン)
│  ├─ picture/mod.rs        渡した命令から、どこに何を描かせたかを組み立てる(ui が使う)
│  ├─ shapes/mod.rs         画面の図形の色を CPU で求める(ui が使う)
│  ├─ ui_gallery.rs         主な画面の PNG と部品表の書き出し(#[ignore])
│  ├─ capture_replay.rs     解析用キャプチャの headless 再生(#[ignore])
│  ├─ perf_bench.rs         GPU の所要時間の計測(#[ignore])
│  └─ common/mod.rs         test-engine の部品に、ダミーの GPU と egui へ渡す RenderState を足したもの
├─ web/                 Web 版: index.html・Trunk.toml(trunk のビルド)・serve.sh / https_server.py(mise run web の https 配信)
└─ assets/
   ├─ shaders/*.wgsl      実行時ロード(配布ビルドのみ埋め込み)
   ├─ presets/*.json      SimParams プリセット(git 管理)
   ├─ strokes/*.json      テストストローク(git 管理。記録時パレット同梱)
   ├─ scripts/*.json      draw コマンドの台本(git 管理)
   ├─ palettes/*.json     パレット = 4色一式(git 管理。default は default_palette() と同値)
   ├─ pigments/*.json     色単体ライブラリ(顔料1個 = 1ファイル。git 管理)
   ├─ music/*.json        かさねおとの演奏の設定(git 管理。default は既定値と同値)
   ├─ fonts/              UI フォント M PLUS 1p(OFL。include_bytes で埋め込み)
   └─ licenses/third-party.txt  依存クレートのライセンス一覧(include_str で埋め込み、
                          「かさねいろについて」が表示する。再生成コマンドはファイル冒頭)
```

crate の依存の向き(上は下に依存しない)。正典は [crates/arch-check/tests/architecture.rs](../crates/arch-check/tests/architecture.rs) の `CRATES` 表で、下の図はそこから起こしたもの:

```
kasaneoto ─→ cue-link, cue-track, cue, music, synth, store, replay, brush, params, pigment
synth ─→ music ─→ cue      cue-link ─→ cue      cue-track ─→ cue, brush, layers, lineart, mix, pigment, replay, tool
draw ─→ studio, gpu, store, script, cue, tool, lineart, brush, canvas, params, pigment, work      script ─→ canvas, layers, params
app ─→ studio, gpu, mix, video, store, cue, tool, layers, lineart, brush, canvas, …
studio ─→ gpu, cue-link, cue-track, cue, journal, work, document, history, replay, tool, layers, lineart, brush, canvas, …
video ─→ gpu, store, journal, replay, brush, canvas, params, pigment
gpu ─→ gpu-wire, work, journal, layers, lineart, mix, tool, paper, brush, canvas, params, pigment
store ─→ work, journal, replay, usage, params, pigment          work ─→ gpu-wire, layers, canvas, params, pigment
journal ─→ layers, lineart, brush, canvas, params, pigment
gpu-wire ─→ lineart, layers, brush, canvas, params, pigment
history ─→ lineart, params      tool ─→ lineart, params      replay ─→ tool, brush, params, pigment
lineart ─→ brush, canvas, geom, params      layers ─→ pigment      brush ─→ params      canvas ─→ geom      lasso ─→ geom
km, pigment, geom, params, paper, clock, keymap, document, cue      (ドメインの葉)      mix ─→ pigment      (mix だけが mixbox に依存する)
usage ─→ keymap
```

- 仕様の概念(ツール・レイヤー・線画・Undo・表示・作品・記録)は各ドメイン crate の型が状態と規則を持ち、studio はその型と GPU をどの順で呼ぶかだけを持ち、app は studio の操作を1つ呼んで画面に出すだけ。GPU に送る形への変換は gpu-wire の `From` / コンストラクタに置く
- 時々刻々の状態(ツール・筆の中身の割当て)のうち shader が分岐に使う値は、`SimParams` の該当欄へ `ToolState::write_params` で写してから uniform にする(フレームの頭と、ツールを変えた直後)
- パスの基準は `store::assets::base_dir()` の1か所: 通常ビルドはリポジトリ直下(store crate の `CARGO_MANIFEST_DIR` の2つ上。どこから起動しても効く)、配布ビルドは exe のあるディレクトリ。assets/ works/ snapshots/ videos/ screenshots/ usage/ はすべてこの直下。works/ snapshots/ videos/ screenshots/ usage/ は git 管理外
- 層は4つ: Domain(仕様の概念のモデル)・Format(gpu-wire / work / journal)・Infra(store / cue-link / kasaneoto / gpu / video / studio / draw / app)・Entry(ルート)。Domain と Format はファイル・環境・時刻・プロセスに触れず、直接の外部依存は serde / bytemuck(Format はさらに serde_json と flate2、Domain は mix だけ mixbox)、推移的にも wgpu / egui / eframe / winit をリンクしない。studio は Infra だが egui / eframe / winit をリンクしない。ファイルの読み書きは Infra が持つ(gpu の WGSL 読み込み・app のフォントなども含む)
- 外部クレートの機能は、アプリとテストで同じ組にする(理由は [design.md](design.md) §3.1)
- これらは `cargo test --workspace --test architecture`(`mise run lint` と `test:quick` に含む)が `cargo metadata` の依存グラフと、構文解析したソースのパスで検査する。crate を足したら `CRATES` 表に層と依存してよい crate を1行足す
- 配布ビルドの埋め込みは、WGSL が gpu の `embed-assets`、既定 JSON が store の `embed-assets` で、ルートの `embed-assets` が両方を有効にする

## 3. GPU リソース

### 3.1 キャンバスの寸法(CanvasSpec)

- `CanvasSpec { width, height, render_width, render_height }`([crates/canvas/src/lib.rs](../crates/canvas/src/lib.rs))。`width` × `height` がシミュ格子(水・顔料・紙・乾燥レイヤー・スナップショット)、`render_width` × `render_height` がレンダ格子(線画3枚と清書ペンの下地・乾燥レイヤーの合成キャッシュ・下地・PNG 書き出し)。シェーダーは寸法を定数で受け取らず、束ねたテクスチャの `textureDimensions` からタイル数(`tile_counts`)とレンダ格子 ÷ シミュ格子の比(`render_scale`)を求める(common.wgsl)
- アプリ側の座標(`screen_to_texel`・ストローク記録の生ポインタ点・線画の履歴・`Splat` の位置と半径・スポイト)はすべてシミュ格子のテクセル単位。レンダ格子への換算はシェーダーの中だけ(§7)
- 選択肢は `CANVAS_PRESETS`(名前つき): 正方形 512 / 1024 / 2048、A6 縦 768×1088 → レンダ 1152×1632、A4 縦 1664×2352(タイル 104×147)→ レンダ 2496×3528(この2つが比 1.5。正方形はレンダ格子 = シミュ格子)。A6 縦・A4 縦は紙の横幅(`paper_width_mm`)を持ち、書き出しの解像度をそこから決める(`print_pixels_per_meter`。A4 縦は約 302dpi)。既定 `DEFAULT_CANVAS` = 正方形 512。実行時の値は `GpuCanvas.spec` が正典で、全テクスチャ・dispatch・読み戻しの寸法がここから決まる
- `CanvasSpec::validate`: シミュ幅は 64 の倍数・高さは 16 の倍数、レンダ幅は 64 の倍数、レンダ格子はシミュ格子を両軸同じ比(1 以上)で拡大したもの、どの辺も 8192 以下。`GpuCanvas::new` / `HeadlessCanvas::new` / 作品の decode が通す
- 寸法の変更 = `Studio::recreate_canvas` で GpuCanvas を作り直す(`SharedCanvas` = `Arc<RwLock<GpuCanvas>>` の中身を差し替える)。コンパイル済みのパイプラインは旧キャンバスから引き継ぐ(`GpuCanvas::reuse_pipelines_from`、§11)。UI はファイルメニューの「新規キャンバス…」(`CANVAS_PRESETS` から選ぶ)
- 混色皿(`Surface::MixPad`)は `MIX_CANVAS` = 正方形 256(比 1)の別インスタンス(本体の寸法変更では作り直さない)
- 幅が 64 の倍数なので、rgba8 / r32float / rgba16float / rgba32float の読み戻しの行バイト数は常に 256B 整列(パディング不要)
- compute の dispatch は軸ごと(シミュ格子 = `width/8 × height/8`、タイル = `width/16/8 × height/16/8`(切り上げ)、線画 = splat の足跡を覆うレンダ格子の範囲。§7)
- VRAM はシミュ格子 1 テクセルあたり約 292B(湿レイヤー ping-pong 96・紙 16・乾燥レイヤー8枚 128・湿レイヤー退避 48・スナップショット 4)+ レンダ格子 1 画素あたり 40B(線画4枚 16・合成キャッシュ 8・下地 16)。2048² で計 ~1.3GiB、A4 縦(比 1.5)で ~1.4GiB(シミュ側 1.08GiB + レンダ側 0.33GiB)。PNG 書き出しの間だけレンダ格子の rgba8 ターゲットと読み戻しバッファ(A4 で計 ~70MB)が増える。乾燥レイヤー8枚が支配的なので、窮屈なら `MAX_LAYERS` を減らす
- テクスチャ・バッファは作成時に wgpu がゼロ初期化する。「全部消す」(`clear`)・水彩のクリア(`clear_wet`)・線画のクリアと Undo(`clear_line`)のゼロ化は、`Features::CLEAR_TEXTURE`(アダプタ対応時だけ要求)があれば `clear_texture`、なければゼロ埋めの `write_texture`

### 3.2 テクスチャ

| テクスチャ | 形式 | 内容 |
|---|---|---|
| 水 | rgba32float × ping-pong 2枚 | r=水量 / g=速度x / b=速度y / a=濡れマスク |
| 浮遊顔料 | rgba32float × 2 | rgba 各チャンネル = 顔料1種(パレットのスロットと 1:1)。水の流れで移流する |
| 沈着顔料 | rgba32float × 2 | 同上。紙に定着した分で移流しない |
| 紙 | rgba32float × 1(静的) | r = 紙ハイト 0..1(0=谷 / 1=山)、g, b = 混ざりムラの場2枚 0..1、a = 未使用。起動時に CPU 生成 |
| 乾燥レイヤー | rgba32float texture array(最大8スライス) | 1スライス = 1乾燥レイヤー、rgba = 4顔料濃度 |
| 乾燥レイヤーの合成キャッシュ | rgba16float × 1、レンダ格子 | 可視な乾燥レイヤーを合成した結果(compose_mode=0 は透過率の積、1 は紙+乾燥層の KM 反射率(リニア))。§5 |
| 下地 | rgba16float texture array(2スライス)、レンダ格子 | 下の乾燥レイヤーを焼き固めた合成結果(0 = 乗算の透過率の積 / 1 = KM 反射率)。`has_base` の間だけ合成の出発点になる。§6 |
| 線画 | r32float × 3(鉛筆・ペン・ハイライト)、レンダ格子 | r = インク濃度 / 不透明度 0..1。ping-pong せず read_write で自己更新。§7 |
| 線画の複製 | r32float × 1(`pen_base`)、レンダ格子 | 清書ペンのストロークを描き始めたときのペン層の複製(ペンの下地)と、範囲の変形を始めたときの対象の層の複製(変形の元の絵)を置く。保存しない。§7 |
| 湿レイヤー退避 | rgba32float × 3(水・浮遊・沈着、COPY のみ) | 水彩ストローク開始時に `current` の3枚を GPU 間コピーで退避し、水彩の undo で書き戻す。最新1本ぶん |

- **ping-pong の反転は水・浮遊・沈着のテクスチャごと**。`GpuCanvas.current` が3枚それぞれの最新の面を1ビットずつ持ち(bit 0 = 水 / 1 = 浮遊 / 2 = 沈着)、各 compute パスは3枚の最新の面を読んで、自分が変えるテクスチャだけをもう片方の面へ書き、その分だけ反転する。書くテクスチャは `COMPUTE_SHADERS` の3列目: splat / transfer / bake / fastdry / rewet / flood = 3枚、advect / diffuse = 水+浮遊、velocity / relax / flowout = 水。compute・display・tilescan の bind group は `current` の値ごとに 8 個。書くのは計算するタイルと2枚が食い違いうるタイルだけ(§8)。線画テクスチャは `current` に依存しない
- 乾燥レイヤー array・線画3枚・下地には作品保存のために `COPY_SRC` / `COPY_DST` を付ける(乾燥レイヤー array はスロットの詰め直し、合成キャッシュは下地への書き写しにも使う)。`copy_texture_to_buffer` に実体が要るので、乾燥レイヤーはスライスビューとは別に実体テクスチャを `dried_texture` として持つ

### 3.3 バッファ

| バッファ | 内容 |
|---|---|
| SimParams uniform | 毎フレーム書く(§11) |
| splat storage | ヘッダ(splat 数・流体へ流す数・腹から穂先へ補充する時間 `brush_dt`)+ splat 列。1回の submit の上限 `MAX_SPLATS=8192` |
| splat_chunks | 塗る筆の受け渡しの塊ごとの「ヘッダ + splat 列」を並べる COPY_SRC バッファ(`MAX_BRUSH_CHUNKS` 個のヘッダ + `MAX_SPLATS` 個の splat)。塊が2つ以上のフレームだけ書き、塊ごとに splat storage の先頭へコピーする |
| 筆の中身 storage | 塗る筆の中身 `Brush`(穂先と腹それぞれ水 + 4色の顔料、64B。read_write)。正典は GPU。CPU は `set` で置き換え、中身が変わったフレームに MAP_READ のバッファへコピーして非同期で読み戻す(§9) |
| 受け渡しの集計 storage | `array<atomic<i32>, 5>`(水 + 4色の顔料、穂先へ入った向きが正、固定小数点。水は × `FLOW_SCALE`、顔料は筆の回数分に直して × `FLOW_DOSE_SCALE`)。splat が足し、brush が穂先へ移して 0 に戻す |
| 顔料個性 uniform | ρ/ω/γ/μ(全レイヤー共通) |
| 混色 uniform | `array<vec4f, MIX_DATA_VEC4S>`(§3.5) |
| LayerUniform | 乾燥レイヤーの重ね順 + visible_mask + 層ごとの濃度倍率(density。重ね順で並べる)+ has_base(下地から合成するか)+ force_mode(0 = compose_mode に従う / 1 = 乗算 / 2 = KM。下地への統合用) |
| ViewUniform | パン / ズーム / 回転(§3.6) |
| アクティブタイル | `raw_active` / `active` / `tile_dirty`(いずれも `array<u32>`、要素数 = (width/16)×(height/16)。添字は行優先(`tile_index_of`))。§8 |

### 3.4 binding レイアウト

compute は種別ごとに6レイアウト(`ComputeLayout`)+ dried_cache:

- **共通**(splat と流体パス。[common.wgsl](../assets/shaders/common.wgsl)): `0/1` 水 src/dst、`2/3` 浮遊 src/dst、`4/5` 沈着 src/dst、`6` SimParams、`7` splat storage(flood だけは同じバッファの先頭を `FloodHeader` + 輪郭の頂点として読む)、`8` 紙(r = 紙ハイト、g, b = 混ざりムラの場)、`9` 顔料個性、`10` 清書ペンの線画(レンダ格子。透水率。読むのは velocity / diffuse だけで、`line_block > 0` のとき `line_coverage` で読む)、`11` アクティブタイルの状態(splat / velocity / relax / flowout / advect / diffuse / transfer が読む。fastdry / rewet / flood は宣言せず全面計算)、`12` 筆の中身、`13` 受け渡しの集計(splat / brush だけが宣言する)
- **bake**: 共通の `0..6, 8` + `9` = 乾燥レイヤーの書き込みスライス(splat なし)
- **raster**(linesplat.wgsl): `0` 対象の線画テクスチャ(read_write r32float、レンダ格子)、`1` SimParams、`2` splat storage(ヘッダの `line_origin` が dispatch 原点)、`3` 紙ハイト(シミュ格子)、`4` 線画の複製(`pen_base`、レンダ格子)。描画先は bind group の差し替えで選ぶ(パイプラインは1本。複製はどの描画先の bind group にも入り、linesplat.wgsl ではペンだけが読む)。linexform.wgsl も同じ bind group を使い、`2` の先頭 48 バイトを `LineTransformHeader`(src / dst の矩形・dispatch 原点・回転角の cos / sin)として読み、`4` を変形の元の絵として読む
- **tilescan**: `0` 水・`2` 浮遊顔料(read。`current` の値ごとの bind group)、`3` SimParams、`4` splat storage、`5` raw_active(write)
- **tiledilate**: `0` raw_active(read)、`1` active(write)、`2` SimParams(common.wgsl が参照するため束ねるだけ)、`3` tile_dirty(read_write)、`4` 紙(タイル数を求めるために寸法だけ読む)
- **water_peak**(waterpeak.wgsl): `0` 水(read)、`1` SimParams(common.wgsl が参照するため束ねるだけ)、`2` 最高水位(f32 のビット列、atomic)。bind group とバッファは測るたびに作る
- **dried_cache**(display.wgsl の `dried_cache_main`): `3` SimParams、`4` 混色の uniform、`6` 乾燥レイヤー array(シミュ格子)、`7` LayerUniform、`14` 合成キャッシュ(write-only storage、rgba16float、レンダ格子)、`15` 下地(2d array、レンダ格子)

display: `0/1/2` 水 / 浮遊 / 沈着、`3` SimParams、`4` 混色の uniform、`5` 紙ハイト、`8/9` 線画(鉛筆 / ペン)、`10` ハイライト(線画3枚はレンダ格子。`apply_lines` が `p × render_scale` で読む)、`11` ViewUniform、`12` アクティブタイルの状態(デバッグ表示モード7)、`13` 乾燥レイヤーの合成キャッシュ(レンダ格子。`p × render_scale` で読む)。

### 3.5 混色の uniform のレイアウト

- 並び = 地の色(紙・白・黒。`mix::GLOBAL_VEC4S`)+ パレット枠(`PALETTE_SLOTS` 個 × `mix::PIGMENT_VEC4S`)。枠 `0..MAX_LAYERS` は乾燥レイヤーのスロット別で、乾かした瞬間の色を持つ。末尾の `LIVE_PALETTE` は湿レイヤー用で、編集のたびに書き替える
- 中身の意味は混色エンジン([crates/mix](../crates/mix/src/lib.rs) の `global_data` / `palette_data` と [mix_mixbox.wgsl](../assets/shaders/mix_mixbox.wgsl))だけが知る。いまは mixbox の latent で、色1つ = vec4 の対((c0..c3)と RGB 残差)
- 乾かすと現行パレットの色を対応スロットの枠へ焼き込む(`GpuCanvas::record_layer_palette`)。同時に `bake_dry(…, palette)` が `LayerStack` の記録パレット(index = slot)へ Palette を丸ごと clone する。名前・物性込みの正典はこちらで、乾燥層パネルの「パレット抽出」が読む。下地への統合で残った層を詰め直すときと作品を読み込むときは、この正典から各スロットの枠を書き直す
- 顔料の編集時は `set_palette` が顔料個性 uniform と `LIVE_PALETTE` の枠だけを `write_buffer`(パイプライン再構築不要)
- 枠の数と `LIVE_PALETTE` は [crates/gpu-wire](../crates/gpu-wire/src/lib.rs)、全体の長さは [prelude.rs](../crates/gpu/src/prelude.rs) が決め、WGSL へは `shader_prelude` が const として渡す

### 3.6 ビューポート変換(ViewUniform)

- `ViewUniform { center: vec2f, span: f32, cos_t: f32, sin_t: f32, aspect: f32, show_water: f32, water_mark: f32 }`(32B。後ろの2つは水位の表示の on/off と、色を変える境の水位)。`encode_frame` がフレームごとに書く
- キャンバス枠(画面)はキャンバスと同じ縦横比で置く([crates/app/src/ui/canvas.rs](../crates/app/src/ui/canvas.rs))
- fs_main が画面 uv → キャンバス uv を `canvas_uv = center + S⁻¹·R(θ)·S·(画面uv − 0.5)·span`(`span = 1/zoom`、`S = diag(aspect, 1)`、`aspect` = キャンバスの横 ÷ 縦)で写してからサンプルするので、拡大 / パン / 回転が全サンプルに一括で効く。uv は縦横で尺度が違うので、縦横同じ尺度の空間で回して戻す(長方形でも回転がせん断にならない)。キャンバス外は `BG_COLOR`(紙の周りの机)
- `zoom ∈ [0.1, 32]`(`canvas::MIN_ZOOM` / `MAX_ZOOM`。1 = 枠いっぱい)。クランプは回転なしなら窓をキャンバス内に(`center` を各軸 `[half, 1−half]`、1 未満では中央に固定)、回転時は `center` だけ `[0,1]` に留める
- `zoom < 1` では、fs_main が画面の1画素の中を `round(1画素が覆うテクセル数)²` 点でサンプルし、リニア光で平均する(キャンバスの外だけの画素は `BG_COLOR` を返して抜ける)
- ポインタ → テクセル変換(描画・スポイト)も同じ写像 `canvas::View::screen_to_texel`(`rotate_uv` が S⁻¹·R(θ)·S)を通す。ズームの固定点・パンも同じ `rotate_uv` を使う
- 「色をつくる」のスポイト(表示色)の読み戻しは画面と同じビューで焼いて画面 uv で索引する。筆へのスポイトは `screen_to_texel` のテクセルを中心に湿レイヤーの浮遊+沈着テクスチャを直接読む。PNG 書き出しは `ViewUniform::default()`(全体・無回転)でレンダ格子へ焼く
- 操作: 拡大・縮小はホイール。1 をまたぐときは 1 で止まり、ホイールを一度休めると先へ進む。回転は Shift+ホイールと ±15° ボタンで 15° 刻み(`canvas::ROTATE_STEP`)・右パネル下端の「回転」のスライダーで自由角。パンは中ボタンまたはスペース+左ドラッグ

## 4. フレームの流れ

`PaintApp::ui` がウィジェットから `gpu::Frame`(本体と混色皿の1フレーム分の入力)を組み立て、最後に `Studio::step` が `GpuCanvas::step` で進める。egui の描画コールバック(`app/callback.rs` の `DrawCallback`)は、studio と共有しているキャンバスの `draw` を呼ぶだけ。compute は `encode_frame` に集約してあり、アプリと headless 駆動(e2e)が同じ `step` を通る:

```
app(毎フレームの頭に1回 advance_clock): SimClock がフレームの経過時間(早送り中は FAST_FORWARD_SPEED 倍)を 1/60 秒の刻み数(最大4。
  シミュが重くて追いつけない間は上限を下げ、時間の進みを遅らせる)に変える。
  水位まで早送りしている間は、代わりに Studio::rush_ticks(GPU が終えた量から決める。上限なし、GPU が詰まっていれば 0)を使う。
  記録・再生は刻みごとに進め、sim_steps = 刻み数 × 速度倍率(一時停止中は 0、1ステップなら 1)。
  本体と混色皿は同じ sim_steps で進む。最小化中と、egui が UI を組み直す2回目以降のパスは 0
ui の各パネル: 入力から Frame を組み立てる(1回目のパスだけ。皿を折りたたんでいれば皿の分は無い)
ui の最後 = Studio::step: 混色皿 → 本体の順に step。step は
  前のフレームまでに積んだ筆の中身の読み戻しを進める → encode_frame → submit。
  splat が1回に送れる数(流体は MAX_SPLATS、線画は LINE_REDRAW_CHUNK)を超えるフレームは、splat 列を分けて
  これを繰り返す(シミュは最後の回だけ進め、筆の中身の置き換えは最初の回だけ、補充の時間は splat の数で配分)。
  sim_steps が MAX_STEPS_PER_SUBMIT(8)を超えるフレームは、残りを splat の無いフレームに分けて続ける。
  塗る筆の受け渡しの塊が MAX_BRUSH_CHUNKS を超えるフレームは、送る前に塊をまとめる
encode_frame:
  SimParams を uniform に write_buffer(スライダー即時反映)
  筆の中身の置き換え(再生のストローク開始)があれば筆バッファへ write_buffer
    (アプリの色・水・拭う・洗う・自動補充はフレーム外でその場で write_buffer)
  splat storage へヘッダ+splat 列を書く(0 個でもヘッダは書く。一時停止中でもブラシは反映。
    fluid_count は線画ツールのフレームで 0。
    線画ツールのフレームは line_origin に dispatch 原点)
  乾燥レイヤーの合成キャッシュ: dirty か pigment_density / compose_mode / edge_aa が変わったフレームだけ dried_cache_main
    (レンダ格子を 8×8 の workgroup で覆う)
  ラスタツール(line_target=Some)→ 専用 line_pass で linesplat.wgsl(線画テクスチャへ直描き。
    splat の足跡を覆うレンダ格子の範囲だけ dispatch)
  (ping-pong するパスが1つもないフレーム = 一時停止中で流体へ筆を流さない、はここで終わり)
  sim_pass:
    tilescan → tiledilate(アクティブタイルの決定。§8)
    塗るツールで splat があるフレームは、受け渡しの塊(Splat.chunk で切る)ごとに次の2つを繰り返す。
    塊が2つ以上なら、塊ごとに splat_chunks から「ヘッダ + splat 列」を splat_buffer の先頭へコピーしてから
    (コピーはパスの外。tilescan はコピー前のフレーム全体のヘッダを読む。補充の時間は塊に等分)
      splat.wgsl(流体ツール: 水+初速+顔料の注入。tool で分岐。塗る筆は穂先と紙の受け渡しを集計へ足す)
      brush.wgsl(塗るツールのみ。1スレッドで、受け渡しを穂先へ → 腹から穂先へ補充)
    sim_steps 回:
      velocity → relax × relax_iters
      → flowout(edge_eta > 0 のときだけ) → advect(水+浮遊顔料)
      → diffuse × diffuse_iters(顔料+水の毛細管拡散)→ transfer(吸着 / 脱着+蒸発)
  筆の中身が読み戻した値より新しく、読み戻しバッファが空いていればコピーを積む
paint:
  display.wgsl でフルスクリーン三角形を描画(合成キャッシュの上に湿レイヤーを発色して重ね、線画・デバッグ表示)
```

- 線画のライブ描画を流体と別の compute パスにするのは、流体パスがペン線を sampled で読むため(同一パス内で read_write と sampled を兼ねると使用範囲が衝突する)
- ボタン駆動の単発パス: **bake**(乾かす = 焼き込み)/ **fastdry**(水だけ除去)/ **rewet**(全面再湿潤)/ **flood**(水張り。囲んだ中だけ水位を上げる)。これらと水彩の undo・作品読込・全部消すの後は `GpuCanvas::mark_tiles_dirty` で全タイルを dirty にする(§8)
- **PNG 書き出し**(`export_image`)は fs_main をレンダ格子の大きさのターゲットへビュー全体・無回転で描いて(レンダ格子の画素と 1:1)読み戻す。ターゲットと読み戻しバッファは書き出しのたびに作って捨て、タイル分割はしない。**スナップショット**(`snapshot`)は同じシェーダーをシミュ格子の大きさの常設ターゲットへ描き、読み戻しバッファは撮るたびに作る。待たずに受け取る形は `begin_snapshot`(動画・「色をつくる」のスポイト・解析用キャプチャの canvas.png・検査)。どちらもフレームを挟まずに呼ばれるので、合成キャッシュが dirty なら先に焼く
- **UI スクショ**(AI レビュー用)は egui 経路: `ViewportCommand::Screenshot` で要求し、返ってきた `Event::Screenshot` を `poll_ui_screenshot`([app/mod.rs](../crates/app/src/lib.rs))が固定パス `screenshots/ui-latest.png` へ上書き保存する。トリガーは UI ボタンと、`screenshots/request-shot` の作成 / 変更を拾う `ScreenshotWatcher`([app/shot_request.rs](../crates/app/src/shot_request.rs))。自身が書く `ui-latest.png` はファイル名で除外して撮影ループを防ぐ。使い方のログの印も同じ経路で撮り、要求の `UserData` に付けた札で返答を区別する

### シェーダー一覧(assets/shaders/)

| ファイル | 役割 |
|---|---|
| common.wgsl | 共通定義(SimParams / Splat / SplatBuffer / Brush / BrushFlow 構造体、濡れ判定、バイリニア補間、`tile_index_of`、色の縁のアンチエイリアス `edge_aa_conc`)。各シェーダーの先頭に連結する(§11) |
| splat.wgsl | ブラシ入力。tool(描画 / リフト / 消去 / 吸い取り)で分岐。描画は穂先と紙が濡れ具合の差で水を受け渡す(穂先の濡れ具合 = 穂先の水 × `Splat.scale`(置く時点の残りの予測)、紙の濡れ具合 = 水位 ÷ (`brush_water` × `SAT_RATIO`))。出るときは穂先の濃さ、入るときは紙の浮遊顔料の濃さで顔料も動く。濡れた紙では水の向きに依らず、穂先の色水が濃い分だけ顔料が接触でも移る(`brush_contact` × min(穂先, 紙の濡れ具合))。受け渡した量を集計へ atomic で足す。出た水は筆の速度(`brush_velocity` × 穂先の濡れ具合 × 進行方向)を持ち、紙の水と運動量で混ぜる。置いたままの splat(`feed`)は初速なし・溶かし戻し弱め |
| brush.wgsl | 塗る筆の中身の更新(1スレッド)。受け渡しの集計を穂先の容量で割って穂先に足し引き → 腹が穂先より濡れていれば `brush_dt` / `brush_refill_time` で腹から穂先へ補充(一方向、顔料は腹の濃さ)。室の容量は「満タンの室だけで乾いた紙をこの長さ塗ると半分」の長さ(`brush_tip` / `brush_hold` × (`brush_radius` ÷ `BRUSH_REF_RADIUS`)^`brush_size_hold`)から。集計は 0 に戻す |
| velocity.wgsl | 速度更新(水面勾配 = 水深 + paper_amp×紙ハイト → 加速)。ペン線の透水率を速度場・にじみ拡張に掛ける。にじみ拡張は乾いたセルの沈着顔料の量でも変える(白い紙は `wick_bare` 倍) |
| relax.wgsl | 発散の反復緩和(δ = −ξ·div。濡れセルのみ、乾いたセルは壁)。自セルと左右上下の δ に要る 13 テクセルを1回ずつ読む |
| flowout.wgsl | FlowOutward(縁の水を抜く)。既定オフ(edge_eta 0 で dispatch ごと省略) |
| advect.wgsl | セミラグランジアン移流(水量・速度・浮遊顔料)に MacCormack 補正を `advect_sharp` の割合で掛ける。補正に要る逆向きの値は、戻り先を囲む4格子点でその場で前進移流して求める(1パス・追加テクスチャなし)。バイリニア補間は濡れたタップだけで重みを割り直す(`bilinear_wet`。濡れたタップが無ければ自セルの値) |
| diffuse.wgsl | 浮遊顔料+水の拡散(陽解法・濡れセル間のみ・保存則あり)。顔料は粒の細かさ μ で per-channel に拡散倍率が変わり、溜まりやすさ φ(紙の谷への寄り `paper_drift`×γ + 混ざりムラ `mix_mottle`)の差で流束が偏る。水は毛細管拡散([note/05](note/05-wet-spreading.md))。水と顔料の流束に、違う色が出会う所だけ、紙の場所ごとの染み込みやすさ(`wet_paths`、紙テクスチャの g)を掛ける。出会いは `MEET_REACH` セル先の両側で、増える顔料と減る顔料が両方あるかで見る。顔料の混ざる速さは水が減ると落ち(`damp_slow`)、代わりに違う色が触れる所では、水が減るほど紙の筋に沿って滲む(`damp_seep`)。ペン線を挟む流束に透水率を掛ける |
| transfer.wgsl | 吸着 / 脱着(ρ/ω で per-channel 変調)+蒸発 |
| bake.wgsl | 乾かす = 乾燥レイヤーへの焼き込み(縁のアンチエイリアスは掛けない)+湿レイヤー全ゼロ |
| fastdry.wgsl | 浮遊 → 沈着に落として水と流れをゼロに(焼き込まない) |
| rewet.wgsl | 全面マスク=1+rewet_water(沈着は既存の脱着で再浮遊) |
| flood.wgsl | 囲んだ輪郭の中(巻き数 ≠ 0)だけ、マスク=1・水 = max(今の水, 張る水)。色と速度は変えない |
| linesplat.wgsl | ラスタ線画。鉛筆 / ペン / ハイライトを対象テクスチャへ直描き(line_mode で見た目を分岐、line_eraser で減算。半径は line_mode と line_eraser でレイヤーごとの描く太さ / 消しゴムの太さを選ぶ = `SimParams::line_radius` と同じ対応) |
| linexform.wgsl | 線画の範囲の変形。`pen_base` の複製を読み、矩形 src の中を切り取って、矩形 dst をその中心まわりに回した中へ引き伸ばして重ねた絵を対象テクスチャへ書く(元からあった線とは max。縮小は dst の1画素が覆う src の範囲を最大 8×8 サンプルで平均) |
| tilescan.wgsl | アクティブタイル第1段。タイルごとに濡れとブラシ近傍を走査して raw_active を書く |
| tiledilate.wgsl | アクティブタイル第2段。raw_active を3×3で膨張し、dirty と合わせて active を確定 |
| waterpeak.wgsl | 濡れたセルの中でいちばん高い水位を求める。水位を見ている間と、水位まで早送りしている間だけ、`Studio::step` の最後に回して読み戻す(3回分まで先に送る) |
| display.wgsl | 表示: 湿レイヤーの濃度に縁のアンチエイリアス(`wet_conc_aa`)→ 層内発色 → レイヤー合成 → 線画合成 → sRGB。デバッグ表示の分岐もここ。縁の再構成は湿レイヤー・乾燥スライス共通の `aa_bilinear`(4×4 テクセルのブロックから、補間する4点それぞれに `edge_aa_conc` を掛けてバイリニア補間。ブロックの「色がある」が揃っていれば素のバイリニア)で、読み込みだけを湿レイヤー用(浮遊+沈着の和)と乾燥スライス用(`dried_conc_aa`。端数 0 = 比 1 では 3×3 だけ読む)に分ける。乾燥レイヤーの合成は compute 入口 `dried_cache_main` がレンダ画素ごとにキャッシュへ焼く(色の関数を共有するため同じファイル) |
| mix_mixbox.wgsl | 混色エンジンの GPU 側。display.wgsl の前に連結する。混色の uniform の宣言・`GROUND_*`・`mix_color` |

## 5. 発色と合成

方針(層内 mixbox / 層間 KM)の理由は [design.md](design.md) §3.4。

- **CPU 側**([crates/mix/src/lib.rs](../crates/mix/src/lib.rs)): 地の色(紙・白・黒)と `Palette` の顔料の latent を計算して uniform で渡す。パレットは起動時に eframe storage から復元し(無い・壊れていれば既定パレット)、UI で編集するたびに再計算する
- **層内**(mix_mixbox.wgsl の `mix_color(conc, ground, pal)`。display.wgsl はこれを呼ぶだけ): 画素ごとに4顔料の濃度比で latent を線形混合 → latent→RGB 多項式(mixbox eval_polynomial の WGSL 移植)。紙とは被覆率 `1−exp(−pigment_density·総濃度)` で混合
- **層間**: 紙(下地があれば下地)→ 乾燥レイヤー(LayerUniform の order 順)→ 湿レイヤーを、白地・黒地の発色から出した R, T でリニア色空間で下から合成(`compose_mode=1`)。`compose_mode=0` は multiply
- **キャッシュ**: 乾燥レイヤーまでの合成は `dried_cache_main` が rgba16float に焼き、fs_main は湿レイヤーだけを毎フレーム発色して重ねる。焼き直すのは乾燥レイヤーの中身・並び・可視性・濃度倍率・記録パレット・シェーダー(`dried_cache_dirty`)か `pigment_density` / `compose_mode` / `edge_aa` が変わったフレームだけ(キー `dried_cache_key`)。各層には縁のアンチエイリアスを掛けてから重ねる。「色がある」の判定は層の濃度倍率を掛ける前の濃度で行い、倍率で縁の位置が動かないようにする。下地は AA 済みの合成キャッシュを写したもの(同じレンダ格子)なので、そのまま出発点にする。フレームを挟まない snapshot / export_image は dirty なら自分で焼く
- **格子**: 合成キャッシュと下地はレンダ格子。`dried_cache_main` はレンダ画素の中心をシミュ座標 `(画素 + 0.5) / render_scale` に直し、乾燥スライス(シミュ格子)をそこで `dried_conc_aa`(縁の再構成 + バイリニア)で評価してから重ねる。比 1 では画素中心がテクセル中心に重なり、テクセルの `edge_aa_conc` そのものになる。fs_main はキャッシュを `p × render_scale` で読み、湿レイヤー(シミュ格子)は画面画素ごとに `wet_conc_aa` で直接評価する

## 6. 乾燥とレイヤー

- 乾かす = bake パスが `(浮遊+沈着) × dry_shift × 粒状感ゲート × (1 + dry_edge×縁バンド)` を texture array の新スライスへ書き、湿レイヤーを全ゼロにする。乾燥レイヤーは縁を階段のまま持ち、縁のアンチエイリアスは合成キャッシュで掛ける
- レイヤーの重ね順・可視性・濃度倍率は `LayerUniform`(order + visible_mask + density)で `dried_cache_main` へ渡す。倍率は読んだ顔料濃度に掛けてから発色・合成する。UI の並べ替えがそのまま合成順になる。並べ替え・表示・濃度の変更は `LayerStack` を編集する `GpuCanvas` のメソッド(`swap_layers` / `set_layer_visible` / `set_layer_density` / `apply_layers`)を通り、その中で uniform の書き込みと合成キャッシュの焼き直しの予約まで済ませる
- **下地への統合**(`merge_into_base`): 下から N 枚だけを並べた LayerUniform を `force_mode` 1 / 2 で2回 `dried_cache_main` に通し、それぞれの合成キャッシュを下地のスライス 0 / 1 へコピーして `has_base` を立てる。続けて残りの層を重ね順のままスロット 0.. へ詰め直す(`compact_layers`。同じテクスチャ内のスライス間コピー。行き先にまだ動かしていない層がいれば空きスロットへ逃がす `compaction_moves`。記録パレットと GPU の混色の枠も同じ順に書き直す)。`clear` で `has_base` を下ろす
- **乾いた層の削除**(`delete_dried_layer`): その層を除いた残りを `compact_layers` で詰め直すだけ(下地には焼かない)
- 水彩の undo: ストローク開始時に `current` の3枚を退避テクスチャへコピーし、Ctrl+Z で書き戻す。「このレイヤーをクリア」も同じく退避してから `clear_wet`(ping-pong の両方をゼロ)する

## 7. 線画

下書き鉛筆・清書ペン・白ハイライトのラスタツール(`Tool::Raster`)。

- **描画経路**: 選択中ツールが `Tool::Raster` のとき `ToolState::line_target()` が `Some(LineLayer)` を返し、`encode_frame` がブラシ入力を `linesplat.wgsl` へ回す。`line_mode` が見た目を分岐(鉛筆 = 柔エッジ・紙目粒状・筆圧→濃さ / ペン = 硬エッジ・筆圧→太さ / ハイライト = 硬めエッジの不透明白・筆圧→不透明度)
- **入力点 → splat**: 清書ペンだけ、生ポインタ点を `LineSmoother`([crates/brush/src/stroke.rs](../crates/brush/src/stroke.rs))に通す。入力1点を1刻みとする 1€ フィルタで位置と筆圧を均し(速度 0 での強さ `pen_smooth`、遮断周波数が速度に比例して上がる割合 `pen_smooth_speed`。速度は生の移動ベクトルを低域通過した大きさ)、0.5px 以上離れた点を centripetal Catmull-Rom で 1px ごとに刻む。次の点が来てから前の区間を確定し、離したとき平滑化した位置を終点まで追わせ、その区間の筆圧に残りの距離に応じた `1 − pen_tail×(1 − 残り/最初の遅れ)` を掛ける。出た点は他の線種と同じく `StrokeState::add_motion` で等間隔にする。ライブ描画と引き直し(`lineart::stroke_splats`)は同じ `lineart::LineStroke` で作る
- **蓄積**: 目標濃度への `max`(1フレーム内で密にサンプルしても一定の濃度へ収束)。清書ペンは目標を `下地 + 量×(1 − 下地)` にする。下地はストローク開始時(ライブは Down、引き直しは `rasterize_line` の頭)に `snapshot_pen_base` でペン層を `pen_base` へ複製したもの
- **格子と単位**: 線画3枚と `pen_base` はレンダ格子(シミュ格子 × `render_scale`)。splat の位置・半径・履歴はシミュのテクセル単位のままで、換算は linesplat.wgsl の中だけ: 画素中心をシミュ座標 `(画素 + 0.5) / render_scale` に直して splat との距離を測り、ペンの縁の遷移帯と `PEN_MIN_RADIUS`・ハイライトの縁は線画の画素の単位、鉛筆の紙目はシミュ格子の紙ハイトをシミュ座標で引く
- **dispatch の範囲**: splat の足跡(位置 ± `SimParams::line_reach` = 基準半径 + 1)を覆うレンダ格子の範囲だけ回す(`LineDispatch::covering`。8×8 の workgroup に丸め、1画素の余白を足す)。原点は `SplatHeader.line_origin`(workgroup 単位の x / y を 16bit ずつ)で渡し、linesplat.wgsl が `global_invocation_id` に足す。足跡の外の画素は値が変わらないので全面を回したのと同じ線になる(`GpuCanvas.line_full_dispatch` で全面に切り替えて検査・計測する)。ライブ描画はフレームの splat 全体で1つの範囲
- **清書ペンの形**: 半径 = `pen_radius × mix(1, 筆圧, pressure_radius)`(筆圧は1回だけ)。覆いは縁を中心にした線画 1 画素の遷移帯。半径が `PEN_MIN_RADIUS`(線画の 0.7 画素)を下回る線は半径をそこで止めて、細さの比だけ濃さを落とす
- **合成**: display.wgsl で色を合成した後、`apply_lines()` が線画をシミュ座標 × `render_scale` でバイリニアに読み、鉛筆(`pencil_red` / `pencil_green` / `pencil_blue` の色 × `pencil_opacity`)→ ペン(濃色)→ ハイライト(白)の順にアルファ合成。`show_pencil` / `show_pen` / `show_highlight` で非表示にできる
- **透水率**: 清書ペン濃度から `perm = 1 − line_block×ペン濃度` を出し、velocity(速度場・にじみ拡張)と diffuse(隣接流束)に掛ける。ペン濃度はシミュのテクセルの足跡 `[ip, ip+1) × render_scale` の面積平均(common.wgsl の `line_coverage`)。`line_block=0` で境界なし(線画を読まない)
- **多段 Undo/Redo**([crates/lineart/src/history.rs](../crates/lineart/src/history.rs)): ストローク単位で生ポインタ点+実効 SimParams を `LineHistory` に持つ。途中で変わった SimParams(E の一時消しゴム・スライダーなど)は、効き始める点の番号と一緒に `RasterStroke::params_changes` に残す。`stroke_splats` は同じ SimParams の区間ごとに splat 列を分け、`GpuCanvas::redraw_stroke` が最初の区間を `rasterize_line`、続きを `continue_line`(ペンの下地を取り直さない)で引く。Undo = 対象テクスチャを履歴の起点の絵へ戻してから残りを引き直す / Redo = 取り消し分を再適用(Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y)。起点の絵は作品を読み込んだ直後の線画(`LineHistory::reset_with_base` が CPU に持つ。空のレイヤーは持たない)で、`write_line` で書き戻す。読み込んでいなければ `clear_line` でゼロにする。レイヤーのクリアと範囲の変形も点のない1件(`RasterStroke::op` = `LineOp::Clear` / `LineOp::Transform`)として同じ列に積み、引き直しはその target の最後のクリアより後だけを使う(`live_strokes`。クリアを挟めばゼロから)。線は `rasterize_line`、変形は `transform_line` で順に適用し直す。`rasterize_line` は連続する splat を 256 個ずつの塊に分けて塊ごとに足跡の範囲だけ dispatch する。塊ごとの [ヘッダ + splat] を1本のアップロード用バッファに並べ、dispatch の直前に splat バッファへコピーするので、1ストロークが1回の submit
- **範囲の変形**(画面側は [crates/app/src/lineselect.rs](../crates/app/src/lineselect.rs)、操作は [crates/studio/src/selection.rs](../crates/studio/src/selection.rs)): 選択ツール(`Tool::Select`)は splat を出さず、矩形 `src`(選んだ範囲)・`dst`(中身の行き先。回す前の矩形)と、`dst` の中心まわりの回転角 `angle` をシミュのテクセル座標で持つ(`LineTransform`)。四隅のハンドルは回した枠の中で対角の隅を止めて `dst` の大きさを変え、丸いハンドルは中心から見たポインタの向きで `angle` を決める。行き先が最初に動いたとき `snapshot_line_base` で対象の層を `pen_base` へ複製し、以後は行き先が変わるたびに `apply_line_transform` が複製を対象へ写してから linexform.wgsl を src と、回した dst を覆う範囲だけ回す(元の絵は複製に残るので、何度掛け直しても結果は行き先だけで決まる)。確定は `LineHistory::push_transform`(テクスチャはプレビューのまま)、取り消しは `restore_line_base`。画素座標への換算は `LineTransform::pixel_rects`: src を画素の境界に丸め、dst は丸めた src を同じ写像で写し、大きさを変えない移動は移動量も画素の整数にする(動かさない変形は元の絵と一致し、回さない移動は補間を通らない)。linexform.wgsl は画素ごとに回転を戻して、回す前の dst の中での位置から src を引く。枠とハンドルは `texel_to_screen`(`screen_to_texel` の逆)で画面へ写して egui で描く。確定・取り消しのボタンは、枠と回転のハンドルを囲む画面上の矩形のすぐ下に `egui::Area` で浮かせる(キャンバスの枠の中に収める。キャンバスより手前のレイヤーなので、ボタンの上の入力はキャンバスへ届かない)
- **記録との関係**: ストローク記録は流体ツールだけが対象(`line_target` が Some の間は recorder をスキップ)

## 8. アクティブタイル

計算範囲を濡れ面積に絞る仕組み。方式の理由は [design.md](design.md) §3.7。

- **判定**: tilescan がタイル(`TILE_SIZE`=16×16)ごとに、動きうる濡れたセル(濡れマスク a > 0.5 で、水・速度・浮遊顔料(> `SUSP_EPS`=1e-6)のどれかが残る)があるかと、このフレームの流体 splat の近傍かを見て `raw_active` を作る。顔料が載っているだけで乾いたタイルや、蒸発で水が尽き浮遊顔料も沈み切ったタイルは立てない(濡れマスクは残るが、水・速度・浮遊が 0 のセルは全パスで不動点。隣から水が入るセルは水の残るセルのタイル+膨張に含まれる)
- **膨張**: tiledilate が 3×3 で膨張して `active` を確定する。1タイル分の余裕は「濡れ前線が1フレームに進む距離 < TILE_SIZE」のための halo(既定 vel_max×sim_steps ≪ 16px)
- **3状態**: `TILE_ACTIVE`(計算)/ `TILE_COPY`(計算しないが dirty → そのパスが書くテクスチャを src→dst に素通しコピー)/ `TILE_COLD`(何も書かずに return)。定数は gpu/prelude.rs が正典
- **dirty**: tiledilate が `dirty = 今フレーム有効か` を残し(3枚共通の1ビット)、次にシミュが進むフレームで有効でなければ COPY として2枚を揃える。COPY のタイルは3枚とも書くパス(splat / transfer)を通った時点で全部が揃う。この更新は「そのフレームに splat か transfer が進む」前提なので、ping-pong するパスが1つもないフレームは tilescan / tiledilate ごと積まない。`current` 側だけを書き替えるフレーム外の操作の後は `mark_tiles_dirty` で全タイルを dirty にする
- **ハザード**: tiledilate が書いた `active` を後続パスが読む storage RAW は wgpu の自動バリアで解決する
- **退避と可視化**: `active_tiles=0` で全タイル有効(全面計算)。デバッグ表示モード7が状態を可視化(計算中 = 緑 / コピーだけ = 青 / 何もしない = 暗く + タイル格子)
- **検査**: e2e の `active_tiles_match_full_compute_on_portrait`(全面計算と同じ絵)、`active_tiles_follow_water_spreading_on_bare_paper`(白い紙へ広がる水がタイルの境目で止まらない。膨張の検査)、`active_tiles_match_full_compute_after_evaporation`(水が尽きた跡の隣に水を置いても同じ絵)と `inactive_tiles_keep_pingpong_in_sync_on_portrait`(2枚を読み戻して比較)

## 9. 入力の経路

```
ペン → Windows Ink(WM_POINTER)→ winit(GetPointerPenInfo で筆圧)→ egui::Event::Touch{force}
  → input.rs PenSource → PointerEvent(論理ピクセル+筆圧 0..1)
  → 水彩は brush::WetStroke(本体・混色皿・記録の再生で共通)/ 線画は lineart::LineStroke(ライブ描画と引き直しで共通)
  → brush::StrokeState(ストローク補間。サンプル間隔は区間内の各地点の筆圧を反映した実効半径から SimParams::splat_spacing)
  → 塗る筆なら brush::load::BrushFrame::drag(各 splat に置く時点の穂先の残りの予測を載せる。乾いた紙に置いた場合 = 最も減る場合。
    予測が CHUNK_MIN_SCALE を下回る splat に Splat.chunk = 1 を付けて受け渡しの塊を切り、予測を 1 に戻す)
  → Splat 列 + BrushFrame → splat storage buffer(塊が2つ以上なら塊ごとの列を splat_chunks にも)
  → 塊ごとに splat.wgsl(穂先と紙の受け渡しを集計)→ brush.wgsl
```

- macOS の winit はペン(タブレット・Sidecar の Apple Pencil)をマウスとして渡し、筆圧を捨てる。`mac_pen` が NSEvent のローカルモニターでペン由来のマウスイベント(subtype = TabletPoint)の `pressure` だけを拾い、`MouseSource` が使う(Web 版の `web_pen` と同じ形)。マウス・トラックパッドは 1.0
- winit(Windows)は筆圧 0 を `force: None` で送る。PenSource は `None` を常に筆圧 0 と読む(筆圧を返さない指タッチは最も細い線になる)
- winit は1メッセージにまとまった過去の位置すべてに受け取った時点の筆圧を付ける。PenSource は同じ筆圧で続けて届いた Move を1つのまとまりとみなし、直前のまとまりの筆圧からこのまとまりの筆圧へ線形に割り振る(`spread_bundles`。記録・再生はこの後の値を使う)
- **キーと修飾キー**: app のキー判定はすべて `keys::pressed` / `keys::held`(`keymap::Action` の割り当てを引く)を通す。マウス操作はホイール・ドラッグ・押下の判定をキャンバスやボタンの処理が持ち、修飾キー(回転の Shift、太さの Ctrl+Alt、持ち替えの Shift、15° 刻みの Shift)だけ `keys::mouse_mods` で表から引く。操作説明のモーダルも同じ表を描く
- `PointerSource` trait で Mouse / Pen を抽象化する。ペン接地中はマウス入力を無視する(egui-winit が Touch からポインタをエミュレートするため二重ストロークになる)
- 筆圧マッピングは `実効値 = 基準値 × mix(1, 筆圧^γ, 効き)` を半径・水量・顔料量に適用(splat.wgsl と CPU 側で同式)
- **筆の中身**: 正典は GPU の筆バッファ(`GpuBrush`)。`Studio` は `brush`(フレーム頭に読み戻した値。描いている間は数フレーム遅れる)と `brush_refill`(自動補充の戻り先 = 最後に色・水・洗うで作った中身)を持つ。色・水・拭う・洗う・自動補充・再生の停止は、`sync_brush`(GPU の完了を待って最新の値を得る。読み戻しが追いついていれば待たない)→ CPU で `BrushLoad` を変える → `set_brush` で筆バッファへその場で write_buffer、の順で置き換える。置き換えをフレームのコールバックに載せないのは、egui が UI を組み直したパスのコールバックを捨てるため。ツールバーの色・水スウォッチと拭うは押した瞬間と押し続けている間の2段で中身を変える。`brush_refill` と自動補充の on/off は eframe storage に保存する
- **混色皿**: 皿の `GpuCanvas` は本体と同じ筆の中身のバッファ(binding 12)を bind する(`GpuCanvas::with_brush`)。読み戻しと CPU からの置き換えは本体の `GpuBrush` だけが受け持ち、皿の側は読み戻さない。`Studio::step` は皿 → 本体の順に進め、皿のフレームで brush.wgsl を積んだら本体の筆の版を進める(`brush_touched_elsewhere`)。読み戻しのコピーは続く本体の `step` が積む。皿のストロークは `PaintApp.mixpad`(別の `StrokeState`・`PenSource`・`MouseSource`)で splat にし、記録・Undo・線画は通さない。`PenSource` は接地点が自分の面の矩形の中のときだけ追跡を始めるので、面ごとに持っても1本のペンを取り合わない。本体の作り直しでは旧キャンバスの筆のバッファを新しいキャンバスへ渡し、皿は作り直さない
- **受け渡しと補充**: CPU はフレームごとに `BrushFrame`(穂先の残りの予測 `scale` と補充の時間 `dt`)を `Frame.brush` で渡すだけで、筆の中身そのものは GPU で進む。受け渡しの塊は `Splat.chunk`(塊の頭に 1)で splat 列に載る。塊の数は1回の submit で `MAX_BRUSH_CHUNKS`(16)まで。超えるフレームは `merge_chunks_to_limit` が隣どうしを均等にまとめ、塊で出る合計を splat に均等に割り振る。`GpuCanvas::write_brush_chunks` が塊ごとの「ヘッダ + splat 列」を `splat_chunks`(`MAX_BRUSH_CHUNKS` 個のヘッダ + `MAX_SPLATS` 個の splat の大きさ)へ書き、encode_frame が塊ごとに splat_buffer の先頭へコピーして splat → brush パスを回す(線画の引き直し `rasterize_line` と同じ形)。補充の時間は `BrushClock` が刻みを溜め、brush パスが走るフレーム(塗るツールで流体へ splat を流すフレーム)でまとめて渡す(上限 2 秒)。記録の再生は `Player` がストロークの始めに `BrushFrame.set` で記録した中身へ置き換えるので、受け渡しまで含めて画面と headless で同じ経路を通る
- **置いたまま**: 塗る筆を置いたまま動かないフレームは、読み戻した穂先か腹に水が残る間、`PaintApp::hold_still` が毎フレーム置いたままの splat(`Splat.feed=1`)を1つ積む。受け渡しの式は同じなので、紙と釣り合うまで色水が出続け、毛細管拡散が外へ運ぶ。ストローク記録は生ポインタ点のみなので置いたままの splat は再生で再現されない
- ストローク記録は補間前の生ポインタ入力と、ストロークごとに筆を下ろした時点の筆の中身(`RecordedStroke.load`)を保存する。`load` の無い記録はそのストロークの顔料スロットを標準の1回分含んだ筆で再生する。時刻は 1/60 秒の刻み番号(JSON のキー名は `frame`)

## 10. 保存

- **JSON ストア**(プリセット・パレット・色・ストローク): `assets.rs` の `json_save` / `json_load` / `json_delete` / `json_list` を共通に使う。保存名は `sanitize_name` で正規化し、書き込みは `.tmp` → rename でアトミックにする
- **作品ファイル**(`works/*.kasane`、[crates/work/src/lib.rs](../crates/work/src/lib.rs)): 先頭に `MAGIC "KSN2"` + メタ長 + メタ JSON(SimParams・現行パレット・レイヤー構成 `[slot, visible, density]`・レイヤーごとパレット・キャンバスの寸法 `width` / `height` / `render_width` / `render_height`・layer_count・has_base)、続けて生ブロブを固定順(f32 の湿レイヤー3 → 乾燥レイヤー → 線画3 → `has_base` のときだけ下地2スライスの f16 生ビット)で並べる。混色の内部データは持たず、読込時に記録パレットから作る。`has_base` は省略時 false、`density` は省略時 1
  - ブロブの寸法: 湿レイヤー・乾燥レイヤーはシミュ格子(`width × height` テクセル)、線画と下地はレンダ格子(`render_width × render_height`)
  - decode はキャンバスの寸法(`CanvasSpec::validate`。選択肢とは照合しない)・メタの layer_palettes と層数の一致・レイヤー構成・ブロブの長さ・末尾の余分なバイトを検査する(`layer_palettes` の不変条件の入口)。現行形式だけを読む
  - 白紙から始まる制作過程の記録があれば、ブロブの後ろに deflate で圧縮して付け、長さをメタの `journal_len` に書く(無ければ省く)。自動バックアップには入れない
  - 読込時に寸法が現在と違えば、その寸法でキャンバスを作り直してから復元する
  - 湿レイヤーだけの読み戻し / 書き戻しは `export_wet` / `import_wet`(`import_state` も湿レイヤーはこれを通す。混色皿の保存が使う)
  - GPU ⇄ f32 配列は `export_state` / `import_state`([crates/gpu/src/persist.rs](../crates/gpu/src/persist.rs))。`export_state` は要求(`begin_export_state`)と完了待ちを続けて行うもので、待てない Web 版は要求だけ出して後のフレームで受け取る([crates/gpu/src/readback.rs](../crates/gpu/src/readback.rs))。読み戻しは全テクスチャのコピーを1回の submit にまとめる。parity は保存せず、読込時に `current=0` へ正規化する
  - 線画の Undo 履歴は保存しない(読込直後の Undo と水彩の undo は効かない)。読み込んだ線画は、そのあとの線画の引き直しの起点として CPU にも持つ(空でないレイヤーだけ。A4 縦で1枚 約 35MB)
- **自動バックアップ**(`works/backup/<作品名>.kasane`、[crates/store/src/backup.rs](../crates/store/src/backup.rs)): 作品ファイルと同じバイト列。元の作品の場所は隣の `<作品名>.path` に書く。`PaintApp::poll_backup` が毎フレーム条件(`Document::backup_due` = 描き足しがあり `BACKUP_INTERVAL` を過ぎた・ストローク中でない・ポインタを押していない)を見て、`export_work` で読み戻した `WorkFile` を別スレッドへ渡し、`backup::write` がエンコードしてアトミックに書いてから同じディレクトリの他の `.kasane` と `.path` を消す。終了時(`on_exit`)は同期で書く。`backup::latest` は更新時刻がいちばん新しい1件を返し、復元は `backup::read` → `PaintApp::apply_work`(作品の読込と同じ差し替え)。書き込みか読み戻しに失敗したら `Document::backup_failed` で印を戻し、次の間隔か終了時に取り直す。eframe の保存先があるときだけ動く(`auto_backup`)
- **Web 版の自動保存**(OPFS の `kasaneiro-draft.kasane`、[crates/app/src/web_draft.rs](../crates/app/src/web_draft.rs) / [crates/app/src/web_storage.rs](../crates/app/src/web_storage.rs)): 作品ファイルと同じバイト列(制作過程の記録を含む)
  - 起動すると `web_storage::find` が Web Locks の鍵 `kasaneiro-draft` を取ってからファイルを探し、あれば `work::decode` → `PaintApp::place_work` → `Document::resumed_from_draft`。鍵が取れない間(約 3 秒まで試す)は、透明なモーダルで触れないようにする
  - 保存: `PaintApp::poll_draft` が毎フレーム `Document::next_draft_step`(タブが隠れたときは1回だけ待たずに保存する)を見て、`Studio::copy_work`(`GpuCanvas::copy_state` が全テクスチャを読み戻し用バッファへ写す)を取り、フレームの外の非同期の処理で、`WorkHead::encode` → バッファを 4MB ずつ map → 記録(`CompressionStream` の deflate-raw)の順に書く。map した範囲は wasm のメモリへ写さずに `Uint8Array` のまま渡す
  - 絵の具が動いた時間は `Studio::step` が `Document::flowed` へ積む(水彩が空の間は積まない)
  - 作品名と未保存の印は localStorage の `kasaneiro-draft` に JSON で置く。絵を消すとすぐに外し、これが無ければ、ファイルが残っていても消した絵と見なす。`kasaneiro-draft-opening` は開いている間だけ置く印で、開いて 1 秒たつか、ページを離れると消す
  - 保存している間の引っかかりは [web/draft-stall.mjs](../web/draft-stall.mjs) で計る(本物の GPU がある PC で、手で回す)
- **制作過程の記録**(白紙から始まるものは作品ファイルの中、開いた作品が起点のものは `works/rec/<作品名>.rec`、[crates/journal/src/lib.rs](../crates/journal/src/lib.rs) / [crates/store/src/journals.rs](../crates/store/src/journals.rs)): `GpuCanvas` が `journal: Mutex<Option<Journal>>` を持ち、Some の間、絵を変える命令を受けるたびに足す
  - 足す所: `encode_frame`(フレーム = パラメータ・1回の submit に分けた splat 列・ステップ数・線画の描画先・筆への指示)と、`clear` / `clear_wet` / `backup_wet` / `restore_wet` / `clear_line` / `snapshot_line_base` / `restore_line_base` / `apply_line_transform` / `transform_line` / `rasterize_line` / `continue_line` / `write_line` / `set_brush` / `sync_layers`(レイヤーの並び・可視性・濃度倍率の全体)/ `merge_into_base` / `delete_dried_layer` / `set_palette` / `bake_dry` / `fast_dry` / `rewet` / `flood`(輪郭と水の量)。失敗して何も変えなかった呼び出しは足さない。別の操作の内側から呼ぶ分は `_quiet` 版(`sync_layers_quiet` など)を通り、足さない。`import_state` / `import_wet` は足さない(作品の読込は記録の起点を替える)
  - params バッファへ最後に書いた値を `params_written` に覚え、記録の起点(ヘッダ)に残す(フレームの外の操作はその値で走る)
  - 形式: `MAGIC "KSJ1"` + ヘッダ長(u32 LE)+ ヘッダ JSON(`JournalHeader`)+ レコード列(種別 u8 + 長さ u32 LE + 本体)。種別 = フレーム(SimParams は前のフレームから変わったときだけ)/ 入力のないフレームの連なり(ステップ数・回数)/ 操作(`Op` の JSON)/ 線画の引き直し / 同じストロークの続きの引き直し / 線画の絵(deflate 圧縮。番号は出てきた順)/ 線画の書き戻し(絵の番号。同じ絵を続けて書くときは絵を残さない)
  - `PaintApp` の扱い: 起動時・新規キャンバス・全部消すで白紙を起点に始める。白紙が起点の記録は `begin_export_work` が `WorkFile.journal` に入れ、作品が起点の記録は保存のとき `journals::save` が書く(作品ファイルの後)。読込では作品の中の記録を、無ければ `journals::load` が返した記録を `Journal::resume` して続きへ追記する(`.rec` は、作品ファイルより古い・寸法が違う・起点が無いときは使わない)。記録がなければ、PC 版は開いた作品ファイルを起点(`journals::keep_session_base`)に新しく始め、Web 版は記録しない。起点は保存のとき作品の名前へ移す(`journals::keep_base`。作品ファイルを上書きする前に呼ぶ)
  - 流し直し: `journal_replay::Replay::start`([crates/gpu/src/journal_replay.rs](../crates/gpu/src/journal_replay.rs)) がヘッダの寸法で `HeadlessCanvas` を作り(起点が作品ならそれを読み込み)、パレット・筆・params を起点の値にして、`Replay::step` がレコードを順に同じメソッドへ流す
  - `Replay::restart_on` は、`HeadlessCanvas` を作らずに渡されたキャンバスを白紙に戻して流し直す(白紙が起点の記録だけ)
- **ファイルの選択**([crates/app/src/file_dialog.rs](../crates/app/src/file_dialog.rs)): `FileDialog::ask_open` / `ask_save` が質問を置き、`PaintApp::poll_files` が次のフレームの頭で OS の画面を開いて(`AskFile`。親ウィンドウに `eframe::Frame` を渡す)、答えの Future を毎フレーム1回ずつ見る。待っている間は `modal_open` が true になる。e2e は `PaintApp::with_file_dialog` で答えを決めた `AskFile` に差し替える
- **制作過程の動画**(`video::encode_journal`): 選んだファイルの隣の `<名前>.part.mp4` へ書き、できたら置き換える。別スレッドで記録を流し直し、`journal::outline` が記録を「描いている間」と「待っている間」に分け、`timelapse::Outline::plan` が選んだ長さか速さからコマの間隔を決める。`Shutter::advance` が答えたコマ数だけ `snapshot` を ffmpeg へ流す。最後に仕上がりを 2 秒分重ねる(選んだ長さに含む)。`HeadlessCanvas::with_format` にアプリの表示先フォーマットを渡すので、画面と同じ色で焼かれる。ffmpeg の scale フィルタで長辺を 1920px に収める
- **Web 版の制作過程の動画**([crates/app/src/web_video.rs](../crates/app/src/web_video.rs)): `FileModal::Filming` を開いている間 `step_canvases` は絵の具の時間を進めず、`poll_web_video` が段を進める
  1. 準備: `begin_export_work` で作品を読み戻し、エンコードして Blob に置く(未保存ならダウンロードもする)。並行して `VideoEncoder.isConfigSupported` で、使える H.264 の設定を選ぶ
  2. 撮影: `Studio::begin_filming` → 毎フレーム `film` で記録を進め、`Shutter` が答えたコマで `begin_snapshot`。届いた RGBA を `VideoFrame` にして `VideoEncoder` へ渡す。GPU に頼む1回の量は `on_submitted_work_done` で測った時間から加減し、頼んだまま・読み戻し中・圧縮待ちの数に上限を置く
  3. 復元: Blob から作品を読み戻し、`Studio::end_filming` が絵・筆・記録を戻す(失敗・取り消しでも必ず通る)
  4. 完成: 圧縮したコマの前に `mp4::header` を付けた Blob を、「動画を保存」でダウンロードする
- **混色皿**([crates/app/src/mixpad_store.rs](../crates/app/src/mixpad_store.rs)): `eframe::storage_dir(APP_ID)` の `mixpad.bin` に `MAGIC "KSM1"` + 1辺(u32 LE)+ f32 LE の湿レイヤー [水, 浮遊, 沈着]。`PaintApp` は eframe の保存先があるときだけ(`mixpad_persist`)、起動時に `import_wet` で戻し、`eframe::App::save` で `export_wet` して書く(アトミック書き込み)
- **PNG 書き出し**(`PaintApp::save_file`): `export_image` で読み戻したレンダ格子そのまま(A4 縦は 2496×3528。切り抜かない)を `export::save_png` が書く。キャンバスの仕様が紙の判のある選択肢(A6 縦・A4 縦)に一致すれば pHYs に 1 メートルあたりの画素数(レンダ幅 ÷ 紙の横幅)を書き、正方形や選択肢にない仕様では書かない
- **リプレイ動画**(`videos/*.mp4`、[crates/video/src/lib.rs](../crates/video/src/lib.rs)): 画面と同じ Device / Queue で別の `HeadlessCanvas` を作り、別スレッドで `Player` → `encode_frame` → `snapshot` を1フレームずつ回す。読み戻した RGBA8(幅×高さ)を ffmpeg(`-f rawvideo -pix_fmt rgba` → libx264 / yuv420p / crf 18)の stdin へ書く。再生が終わってから `TAIL_FRAMES`(2 秒)だけ入力なしで撮り続ける
  - ffmpeg の場所: 環境変数 `KASANEIRO_FFMPEG` → `base_dir()` 直下の ffmpeg(.exe) → PATH。Windows では `CREATE_NO_WINDOW` で起動する
  - UI は `VideoJob::stage` の進捗(制作過程の動画では流し終えたステップ数、リプレイ動画では書き終えたフレーム数 ÷ 予定数。すべて流し終えると仕上げ中)と、かかった時間から見積もった残り時間を出す([crates/video/src/progress.rs](../crates/video/src/progress.rs))。取り消しは次のフレームの前で打ち切り、ffmpeg を止めて書きかけを消す。完了は `ui()` が毎フレーム `poll_video_export` で拾う(同時に1本)

## 11. ホットリロードとパラメータ反映

- WGSL は `assets/shaders/` から実行時ロード。notify で監視し、保存で `rebuild_pipelines()`。コンパイルエラー時は描画をスキップしてエラーオーバーレイを出し、直前の正常なパイプラインで続行する
- **シェーダーの連結**: `shader_prelude()`(Rust と共有する const: タイルの大きさ・レイヤー数・混色の枠・筆の定数など。一覧は [prelude.rs](../crates/gpu/src/prelude.rs))+ common.wgsl + 本体。display.wgsl だけは本体の前に混色エンジンのファイル(`mix::SHADER`)が入る(`prelude::shared_shaders`)。エラーの行番号は `ShaderSource` が覚えた境目で元のファイル名と行へ戻して表示する
- compute パイプラインは `COMPUTE_SHADERS` の表(WGSL ファイル名 → レイアウト種別・湿レイヤーのどのテクスチャを書くか)から作る。書くテクスチャの列とシェーダーの `textureStore` の一致は単体テスト `wet_writes_match_shaders` が検査する。参照は名前引き `Pipelines::compute("splat.wgsl")`、実行順は `encode_frame()` のハードコード
- **パイプラインの共有**: 連結した WGSL はキャンバスの寸法に依らないので、コンパイルは起動時の本体キャンバスとホットリロードの1回ずつだけ。混色皿と作り直したキャンバスは `reuse_pipelines_from` で同じパイプラインを使う(表示先フォーマットは同じであること)。動画の書き出しは別スレッドの `HeadlessCanvas` が自分でコンパイルする
- `SimParams` は毎フレーム uniform へ書く(スライダー即時反映)。WGSL の uniform 規則(16 バイト整列)に合わせ、サイズと足すときの手順は [parameters.md](parameters.md) §11
- **配布ビルド**(`cargo build --release -p kasaneiro --features embed-assets`):
  1. `assets/shaders/` を `include_dir!` で埋め込む(取得元の分岐は `GpuCanvas::shader_source` の1か所。ファイル監視は無効)
  2. 既定 JSON(pigments / palettes / presets / strokes / music)も埋め込み、初回起動時に `assets::seed_default_assets()` が exe 隣へ書き出す(ディレクトリ単位で「無ければ書く」— ユーザーの編集・削除を復活させない)
  3. パス基準が exe のディレクトリになる
- **Web 版**(`wasm32-unknown-unknown`、試作): 埋め込みは配布ビルドと同じ `include_dir!` で、シェーダーと既定 JSON は feature なしで常に埋め込む。プラットフォーム依存の切り分けは `cfg(target_arch = "wasm32")` で、次の所だけにある
  - store: `read_named` / `list_names` は埋め込みから読み、`write_atomic` は Err(プリセット・パレット・色は保存できない)
  - gpu: ファイル監視(`ShaderWatcher` / `ScreenshotWatcher`)は何もしないスタブ。`rebuild_pipelines` はエラースコープを待たずログへ出す。読み戻しは `Readback` の `poll` で後のフレームに受け取り、同期で待つ読み戻し(`Readback::wait`・`recv_mapped`)は待たずに Err、筆の `sync` は届いている最新の読み戻しを返す。notify / pollster はリンクしない
  - app: 作品と PNG は `web_files` が出し入れする(`begin_export_work` / `begin_export_image` で要求 → `poll_files` が毎フレーム見て、届いたら Blob のダウンロードで渡す。開くのは `<input type="file">` → `store::works::parse`)。制作過程の動画は `web_video` が作る(§10)。描きかけの絵は `web_draft` が自動で保存する(§10)。混色皿は保存しない。筆圧は `web_pen` が canvas の Pointer Events から拾い、`MouseSource` が使う。`raw_input_hook` でタブが隠れていても見えている扱いにする(裏のタブで開いたときの panic を避ける)。chrono は `wasmbind`
  - ルート: `main` が WebGPU だけ(`Backends::BROWSER_WEBGPU`)の `WebRunner` を `canvas#kasaneiro` へ起動する
  - ビルドと配信は `mise run web`([web/serve.sh](../web/serve.sh): `trunk watch` で `target/web-dist/` を作り直しつつ、LAN の IP を SAN に入れた自己署名証明書で 0.0.0.0 の https 配信)。リリースビルドは `mise run web:build`(`target/web-dist-release/`)
- **CI**: [.github/workflows/ci.yml](../.github/workflows/ci.yml)。PR と main への push で次を回す
  - `check`(windows-latest): `mise run lint`(crate 構成の検査 + clippy の警告をエラー扱い)と `mise run test:unit`(画面のテストを含む、GPU の要らない全テスト)。Linux でないのは eframe を wayland / x11 なしで使っていて Linux ではビルドできないため
  - `e2e-part`(macos-26 で2つ並列。仮想の GPU を Metal で使う): `ui` = `mise run test:e2e` の E2E と `mise run ui:gallery`、`canvas` = `mise run test:engine` の5本
  - `e2e`(ubuntu-latest。`e2e-part` が2つとも通ったら動く): 書いた画像を artifact `images` にまとめ、PR では main 側の親コミットの `images` と [compare_images.py](../.github/scripts/compare_images.py) で比べて `visual-diff` に置く
  - `scripts`(ubuntu-latest): `.github/scripts/` のテスト
- **マージの振り分け**: [.github/workflows/gate.yml](../.github/workflows/gate.yml)。PR の ci / pages が終わったときと、PR に push したとき・本文を直したとき([pr-changed.yml](../.github/workflows/pr-changed.yml) を経由)に main にある版が動き、差分・検査の結果・`visual-diff`・PR の本文から [merge_gate.py](../.github/scripts/merge_gate.py) が「自動マージ可」か「要確認」を決め、ラベルと理由のコメントを付ける。マージはしない。PR のファイルは読むだけで実行しない(理由は [design.md](design.md) §3.12)
- **Web 版の公開**: [.github/workflows/pages.yml](../.github/workflows/pages.yml)。main への push(と `workflow_dispatch`)で ubuntu-latest 上の mise から `mise run web:build` を回し、[web/smoke.mjs](../web/smoke.mjs) がそれをソフトウェア描画の Chromium で開いて、起動して青い線を1本描けること、PNG を書き出せること、ページを更新しても線と作品名が残ること、全部消すと自動で保存した絵も消えること、保存した作品を開き直すと線が戻ること、制作過程の動画が再生できて最後のコマに線があり、書き出した後も取り消した後も絵が元のままなことを確かめてから、`target/web-dist-release/` を GitHub Pages へ置く。PR では公開の手前まで回す。サブパス(`/kasaneiro/`)で配信されるので、`web/Trunk.toml` の `public_url` は相対(`./`)にしている
- **リリース**: [.github/workflows/release.yml](../.github/workflows/release.yml)。`v*` タグの push で windows-latest 上の mise(`mise.toml` の rust)から `mise run release` を回し、`target/release/kasaneiro.exe`・`kasaneoto.exe` と `assets/licenses/third-party.txt` を `kasaneiro-<タグ>/` フォルダごと `kasaneiro-<タグ>-windows-x64.zip` にまとめて Release に添付する(本文は `--generate-notes`)。exe を直接添付しないのは、Chrome が署名のない実行ファイルのダウンロードを止めるため。`workflow_dispatch` は artifact のアップロードまでで Release は作らない

## 12. テスト

`cargo test --workspace` で全テスト(エンジンと操作のテストと E2E は GPU 必須)。件数は [status.md](status.md) §1.4。検証の分担の考え方は [design.md](design.md) §2。

| 対象 | 内容 |
|---|---|
| km crate | KM 純関数(簡約 vs 一般式の一致・K,S 往復・透明 / 不透明 / グレーズ・K=0 で NaN にならない) |
| pigment / mix crate | 物性の範囲とクランプ、古い JSON の既定値 / 黄+青=緑、地の色と顔料の色の往復 |
| params / brush / paper / clock crate | SimParams 整列・筆圧式、splat 補間と間隔、清書ペンの手ぶれ補正、筆の中身(取る・浸す・拭う・洗う・受け渡しの予測)、紙の生成、固定刻みの時計 |
| canvas / geom crate | キャンバスの判の検証・印刷解像度、View の拡大・パン・回転(縦長でも形が歪まない)と画面⇄テクセルの往復 |
| document crate | 保存・読込・復元・白紙に戻したときの作品名と未保存の印、自動バックアップの時機 |
| lineart / layers / tool / history crate | 線画の履歴の引き直し規則と範囲の変形、乾いた層の統合・削除の詰め直しと不変条件、レイヤー切替とツール・一時消しゴムの規則、統一 Undo の順序規則 |
| replay crate | 記録 → 再生の往復、記録時のツール・筆の中身の再現、記録時パレット同梱の JSON |
| script / draw crate | 台本の全手順の読み取り、書き間違いを手順の番号付きで断る、下描きの縮小、曲線と速さ、コマンドの指定、同梱の台本が使う色 |
| cue / cue-track / cue-link / music / synth / kasaneoto crate | 合図の間引き・速さ・順序、JSON と UDP の往復と版違いの拒否、拍・和音・場面・譜面の規則、波形の時刻・左右・範囲、同梱の記録が合図になること・同梱の設定とコードの既定値の一致 |
| gpu-wire / work / journal / store crate | GPU に送る Pod の配置と dispatch 範囲、作品ファイルの往復と破損の拒否、制作過程の記録の往復と書きかけの扱い、保存名の正規化・JSON ストア往復、同梱アセットの読込とコード既定値の一致 |
| gpu / app crate | 各パスが書くテクスチャと WGSL の一致、シェーダーエラー行番号補正、混色皿の保存形式、筆圧の補間、キャプチャのパラメータ差分 |
| [crates/arch-check](../crates/arch-check/tests/architecture.rs) | crate 構成: workspace 内の依存が表どおり・層ごとに許した外部 crate だけ・eframe は app とルートだけ・studio は推移的にも egui / eframe / winit をリンクしない・wgpu は gpu だけ・mixbox は mix だけ(WGSL を含めて名前が混色エンジンとクレジット表示の外に出ない)・Domain / Format 層のソースがファイル・環境・時刻・プロセスを参照しない。コードの規則: Domain 層で公開フィールドを持つ構造体は `DATA_TYPES` 表のデータだけ・キー判定は `app::keys` だけ・`COMPUTE_SHADERS` 表と `assets/shaders/` と使う側の一致・全 crate が `[workspace.lints]` を引き継ぐ |
| [tests/shader_compile.rs](../tests/shader_compile.rs) | 全シェーダーをプレリュード付きで naga 検証 |
| [tests/sim_params_layout.rs](../tests/sim_params_layout.rs) | SimParams の Rust 定義と common.wgsl の struct のフィールド名・順序・型の一致 |
| [crates/test-engine/tests/engine_watercolor.rs](../crates/test-engine/tests/engine_watercolor.rs) | `HeadlessCanvas` でストロークを再生し(アプリの再生と同じ `Player` → `encode_frame` 経路)、wet-on-wet / グレージング / 消去 / 削り / ステイニング差 / アクティブタイルの不変条件を判定。線画は `line_stroke`(ライブ描画と同じ経路)/ `redraw_lines`(Undo と同じ経路)で引き、足跡の範囲と全面の dispatch の一致・レンダ格子 1.5 倍でのインク量と透水率・弱い筆圧の細い線が欠けないこと・範囲の変形を確かめる。レンダ格子の書き出しは、寸法・比 1 でスナップショットと一致・乾かす前後と下地への統合で見た目が変わらない(比 1.5 でも)・比 1.5 をリニア光で面積平均してシミュ格子へ縮小すると比 1 と一致(色の有無が一様な領域はテクセルごと、縁をまたぐ 8×8 窓は平均色)・作品の往復(比 1.5、下地あり)・A4 縦の寸法と pHYs を見る(A4 の絵を `target/tmp/e2e/a4_export.png` に残す) |
| [crates/test-studio/tests/studio_video.rs](../crates/test-studio/tests/studio_video.rs) | 記録を MP4 に書き出し、フレーム数と最後のフレームに絵があることを確かめる / 取り消しで書きかけが残らない。ffmpeg が起動できなければ何もせず通す |
| [crates/test-engine/tests/engine_journal.rs](../crates/test-engine/tests/engine_journal.rs) | 同じストロークを流した2枚の `HeadlessCanvas` が、湿レイヤー・乾いた層・筆の中身までビット単位で一致することを確かめる(制作過程の記録の流し直しの前提。アプリの記録を流し直して実際のキャンバスと比べる検査は E2E にある) |
| [crates/test-studio/tests/studio_operations.rs](../crates/test-studio/tests/studio_operations.rs) | `Studio` をウィンドウも egui のコンテキストもなしで操作し、描く・乾かす・層の並べ替えと統合・スポイト・作品の往復と、水彩と線画(清書ペンの重なり・途中で消した線・範囲の変形・クリア)が元に戻す/やり直しで同じ絵に戻ること、描いている途中の操作が効かないこと、失敗が結果に残ること、範囲選択が縦長のキャンバスの中に収まること、水張りが囲んだ中だけを均一に濡らして色を変えないこと、画面のキャンバスで動画を撮ると最後のコマが描いた絵になり、撮った後も途中でやめた後も絵と記録が元に戻ることを確かめる |
| [crates/test-studio/tests/studio_draw.rs](../crates/test-studio/tests/studio_draw.rs) | 台本を半分の大きさで描き、塗る・消す・線画の色、続きの筆の減り、途中の画像、作品を開き直した絵と制作過程の記録を流し直した絵の一致、描けない手順で番号を出して止まることを確かめる |
| [tests/ui.rs](../tests/ui.rs) | GPU 不要。egui_kittest で PaintApp 全体を起動し、マウス・ペン(筆圧付き Touch)・ツールボタン・モーダル・乾かすを実入力で送って、エンジンへ渡した命令(どこに・どの太さと顔料で描いたか、線画の消去・変形・取り消し)・筆の輪とゲージの色・部品の状態を判定 |
| [tests/e2e.rs](../tests/e2e.rs) | 画面の操作から本物の絵までを通す最低限の確認: ドラッグした所に色が付く(表示を回したときも)、線画の元に戻す、スポイト(紙・混色皿)、塗った後の筆の輪、保存して開き直した絵と制作過程の記録の一致、動画の書き出し |
| [tests/ui_gallery.rs](../tests/ui_gallery.rs)(ignore) | 主な画面(レイヤーごとのパネル・モーダル・メニュー・明暗のテーマ・小さい窓)を `target/tmp/ui-gallery/` に PNG と部品表(名前・寸法・コントラストの概算)で書き出す。合否は判定せず、[ui-reviewer](../.claude/agents/ui-reviewer.md) が読む |
| [tests/perf_bench.rs](../tests/perf_bench.rs)(ignore) | キャンバスの全選択肢で乾いた紙・一部濡れ・全面計算・全面濡れ(全タイルが計算中)のフレーム時間と、乾燥レイヤー 0 / 8 枚の表示時間・合成キャッシュの焼き直し・PNG 書き出しの画像づくりを表で出す(`perf_bench`)。清書ペンのライブ描画1フレームと Undo の引き直しを、足跡の範囲と全面の dispatch で比べる(`perf_lines`)。キャンバスの作り直しの時間を、パイプラインを引き継ぐときとコンパイルし直すときで比べる(`perf_new_canvas`)。満タンから水位 40% まで早送りする時間を、一筆と全面で測る(`perf_rush_to_water_level`)。`cargo test --workspace --test perf_bench -- --ignored --nocapture` |

- エンジンと操作のテスト・E2E の結果画像は `target/tmp/e2e/*.png`。落ちたらまず画像を見て、体験として正しければ閾値側を直す
- UI 要素は AccessKit の名前(キャンバス・「塗る色 N: 顔料名」・ボタン文字)で引く。step_dt は実機と同じ 1/60 秒
- 画面のテストは、計算も描画もしない wgpu の noop バックエンド(`dummy_gpu`)で動かす。渡した命令は制作過程の記録から組み立て([tests/picture/mod.rs](../tests/picture/mod.rs))、筆の輪やゲージの色は egui の図形を CPU で1点ずつ塗って求める([tests/shapes/mod.rs](../tests/shapes/mod.rs))。塗って減った筆や拾った色のように GPU から読み戻して決まる値は確かめられない
- GPU が要るテストの wgpu デバイスは test-engine の `test_gpu`(ウィンドウなし)で、アダプタは実 GPU(ディスクリート → 内蔵の順)を選ぶ([crates/test-engine/src/lib.rs](../crates/test-engine/src/lib.rs))。Adapter・Device・Queue はテストのプロセス全体で1つ(`OnceLock`)を使い回し、画面のテストは egui の `Renderer` だけを呼ぶたびに作る([tests/common/mod.rs](../tests/common/mod.rs) の `render_state`。egui の `Renderer` は描画の状態を持つため。Device をテストごとに作ると並列実行で NVIDIA の Vulkan ドライバ内のデッドロックに入る)。`KASANEIRO_TEST_ADAPTER=cpu` でソフトウェアラスタライザ優先(Windows では DX12 WARP)になる
- **テストは責務で置き場所と名前を分ける**: うまく描けるか = test-engine の `engine_*`、操作の結果の絵 = test-studio の `studio_*`、画面が正しい値を渡すか = ルートの `ui`、画面から絵までの通し = ルートの `e2e`。GPU が要らないのは `ui` だけで、`mise run test:unit` に入る。GPU が要るものは `mise run test:engine` と `mise run test:e2e`
- **`mise run test:changed`** は、`origin/main` との差分(コミット前の変更も含む)から、画面・エンジン・操作・E2E のうち回すものを選ぶ。変わった crate に、テストを持つ crate が依存していなければ飛ばす。文書・CI・Web 版の枠だけなら何も回さず、`assets/`・`Cargo.lock`・ルートの設定が変わったら全部回す。CI はこれを使わず、毎回すべて回す

## 13. かさねおと(音)

```
かさねいろ(app)                               かさねおと(kasaneoto)
 apply_pointer_events / Player::touches          cue_link::Receiver(受信のスレッド)
 乾燥ボタン / 筆の中身(brush_load)               → mpsc → Engine(音声のスレッド)
  → CueOut → cue_track::CueTracker                   → music::Band(合図 → 音の列)
  → cue_link::Sender ──── UDP 127.0.0.1:47810 ──→    → synth::Synth(音の列 → 波形)→ cpal
```

- **合図**(1通 = 1つの JSON。`{"v":1,"type":"stroke_move",…}`。値は 0..1、位置は左上が原点)

| type | 欄 | 出るとき |
|---|---|---|
| `stroke_begin` | tool, x, y, pressure | 筆を下ろしたフレーム。色が変わっていれば `brush` を先に出す |
| `stroke_move` | x, y, pressure, speed | 触れている間、30Hz(止まっていても)。speed 1 = 毎秒 1.5 キャンバス幅 |
| `stroke_end` | secs, distance | 離したフレーム |
| `brush` | color(h, s, v。顔料がなければ null), water | 変わったとき(最大 10Hz)と、変わらなくても毎秒 |
| `dry` | action = bake / stop / rewet | 乾燥操作が成功したとき |
| `stack` | count, base(下地があるか) | 乾いた層の様子が変わったとき(最大 10Hz、乾かした直後はすぐ)と、変わらなくても毎秒。続けて `layer` を枚数分出す |
| `layer` | index(下から), color(主な色), strength(濃度倍率。隠していれば 0) | 同上 |

- 版(`cue_link::VERSION`)が違う合図は読まずに警告を出す
- 層の主な色は `cue_track::LayerInk` が slot ごとに持つ。層の削除・統合では残った slot を `keep` に、作品の読込では `forget` を呼んで対応を保つ。送らない間も追い続ける
- `CueOut::send` をキャンバスの描画の直前に毎フレーム1回呼ぶ。送信はノンブロッキングで、失敗は無視する
- `Band` はサンプル数で時刻を数え、4/4 の1小節を16分音符16個で進める(裏の16分は `swing` の割合だけ遅れる)。曲の位置は `tune_bar`(AABB の32小節)で、和音・旋律・刻みを設定の譜面(`part_a` / `part_b` ほか。書き方は `phrase.rs`)から引く。乱数の種は固定。拍とずらして鳴らす音は `later` に残りのサンプル数で積む
- **場面**(`Scene`)は小節の頭で、描く勢い(`energy`)と `scenes` の敷居から選ぶ。上がるのは1小節に1段、下がるのは敷居の 0.7 倍を下回ったとき

| 場面 | 鳴るもの |
|---|---|
| Quiet | 鳴り続ける和音・電子ピアノの和音・遠い旋律(4小節のうち2小節) |
| Arp | + 分散和音 |
| Beat | + 低音・打楽器。筆を下ろした音は次の16分音符まで待つ |
| Full | 旋律が前に出て全小節で鳴る(1オクターブ上を薄く重ねる)。和音の音量と明るさが最大 |

- どの場面でも、筆を下ろした音・層の声・遠い音(`drift`)は鳴る。描かないまま `bed.silence_secs` 経つと8小節かけて消え、遠い音と層の声1つだけが残る。次に描いた小節から曲を始め直す。「乾かす」は次の小節の頭で次の節へ飛ばす
- 乾いた層の声は `weave.rs` の `Weave`。4小節 = 32個の8分音符のどこで歌うかを、色と層の位置から毎回計算する。高さは和音の音を低い順に並べた梯子(`Chord::rung`)の段で、隣の声が最後に鳴らした音を避ける
- `Synth` は音(`Instrument`)を4つの束(電子ピアノ・伸びる音・打楽器・低音)に分けて混ぜる。電子ピアノは揺れと広がり(`chorus.rs`)を通す。電子ピアノと伸びる音は付点8分のこだま(`echo.rs`)へ、低音とバスドラム・ハイハット以外は残響(`reverb.rs`。全域通過4段 → 8本の FDN)へ送り、送り量は楽器と奥行き(`Place`)で決まる。鳴り続ける和音(`bed.rs`)は4音 × 左右 × 4本ののこぎり波で、和音ごとにクロスフェードする。バスドラムのたびに打楽器以外を沈め(`pump`)、最後に全体を軽く抑えて -1dB で丸める
- 設定を差し替えても拍と曲の位置を保つ。`MusicSettings::check` が譜面の長さ・読めない字・`chords` に無い和音の名前を見つけ、読み込みのエラーにする
- 設定(`assets/music/<名前>.json`)は notify で見張り、保存で読み直す。読めなければ前の設定のまま鳴らす
- 出力先が切れたら 2 秒ごとに開き直す。鳴らせない間の合図は捨てる
