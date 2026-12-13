//! シミュレーションと描き味の調整パラメータ([`SimParams`])と、それに付随する定数。

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// ストロークに splat を置く間隔 = 筆圧を反映した実効半径 × これ(下限 1px)
pub const SPLAT_SPACING: f32 = 0.25;

/// 弦の補正の上限: 塗る筆の受け渡しは、筆跡の縁のセルほど 1 回なぞる間に触れる splat が少ない
/// (弦の長さ ∝ √(1−(u/r)²)、u = 中心線からの距離)分を 1 splat あたりに掛け戻す
/// (touch = contact ÷ √(1−(u/r)²)、splat.wgsl)。縁で発散するのでここで頭打ち
pub const CHORD_MAX: f32 = 3.0;

/// 塗る筆の 1 splat の触れ方(touch = clamp(r − d + 0.5, 0, 1) × min(1/√(1−(u/r)²), CHORD_MAX))を
/// 円で積分した面積 ÷ πr²(進んでいる splat の値。止まっている splat は 1.0)
pub const FOOTPRINT_RATIO: f32 = 1.25;

/// 塗る筆の穂先が触れる範囲を中心を通る直線に沿って積分した長さ ÷ r(= 1回なぞって濡れる帯の幅 ÷ r)
pub const CROSS_RATIO: f32 = 2.0;

/// 塗る筆の容量の基準半径(テクセル): この半径の筆は brush_hold / brush_tip の長さ塗ると半分になる。
/// 半径 r の筆の容量はこれに (r / BRUSH_REF_RADIUS)^brush_size_hold を掛けた長さで決まる
pub const BRUSH_REF_RADIUS: f32 = 16.0;

/// 水ブラシ(brush_radius)の太さの上限(テクセル)。スライダーと Ctrl+Alt+ドラッグが共有する
pub const BRUSH_RADIUS_MAX: f32 = 256.0;

/// ラスタ線画(鉛筆・ペン・ハイライトと各消しゴム)の太さの上限(テクセル)
pub const LINE_RADIUS_MAX: f32 = 64.0;

/// 紙が満タンに濡れた水位 = brush_water × これ。満タンの筆で乾いた紙を1回なぞり、
/// 筆跡の幅の中で均された後の水位の計測値(docs/memo/2026-11-01-brush-exchange.md §6)
pub const SAT_RATIO: f32 = 4.3;

/// 全シミュレーションパラメータの唯一の置き場。
/// フィールドを足したら: ①ここに1行 ②src/app/ui/ の該当パネルにスライダー1行 ③common.wgsl の struct に1行
/// (名前・順序・型の一致は tests/sim_params_layout.rs が検査する)。
/// メモリレイアウトは WGSL の uniform 規則(16 バイト整列)に合わせること。
/// 全体サイズは 16 の倍数を保つ(71 フィールド + 末尾の #[serde(skip)] な _pad: [f32; 1] = 288B。
/// 次に足すときは _pad を1つずつ実フィールドへ置き換え、使い切ったら末尾に _pad: [f32; 3] を置き直して
/// 16B 境界を保つ。_pad は WGSL 側には書かない。手順は docs/parameters.md §11)。
/// serde(default): JSON にないフィールドは Default 値で埋める(パラメータを増やしても古い JSON が読めるように)。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
#[serde(default)]
pub struct SimParams {
    /// ブラシ半径(テクセル単位)
    pub brush_radius: f32,
    /// 水量: 満タンの筆で塗った紙の水位の目安。紙が満タンに濡れた水位 = brush_water × SAT_RATIO で、
    /// 塗る筆は紙をこの水位 × 筆の濡れ具合まで濡らす(splat.wgsl の受け渡し)。
    /// 削りが濡らす水量(1 splat あたり)にも使う
    pub brush_water: f32,
    /// splat 時にストローク方向へ与える初速
    pub brush_velocity: f32,
    /// シミュレーションの時間刻み
    pub dt: f32,
    /// 移流強度: 水面勾配 → 加速度の係数
    pub accel: f32,
    /// 速度減衰(粘性の代用。1ステップあたりの減衰率)
    pub damping: f32,
    /// 発散緩和の係数 ξ(Curtis 1997 の既定は 0.1)
    pub xi: f32,
    /// 発散緩和の反復回数(1ステップあたり)
    pub relax_iters: u32,
    /// 速度上限(セル/ステップ)。CFL 的制約として 1.0 以下を推奨
    pub vel_max: f32,
    /// デバッグ表示モード: 0=通常 / 1=水量ヒートマップ / 2=速度場 / 3=湿りオーバーレイ /
    /// 4=浮遊顔料 / 5=沈着顔料 / 6=紙ハイト / 7=アクティブタイル(display.wgsl が分岐)
    pub display_mode: u32,
    /// デバッグ表示の輝度スケール
    pub display_gain: f32,
    /// にじみ拡張率: 濡れた隣の水量に比例して乾いたセルのマスクが育つ速さ(0=固定マスク)。
    /// そのセルの沈着顔料の量で変わる(wick_bare / wick_ref)
    pub wet_expand: f32,
    /// 1 splat あたりに置く顔料量(標準の1回分を含んだ満タンの筆のとき。0 = 水だけのブラシ)
    pub brush_pigment: f32,
    /// 吸着率: 浮遊顔料が紙へ沈着する速さ(水が少ないほど強く効く)
    pub deposit_rate: f32,
    /// 脱着率: 沈着顔料が水に浮き上がる速さ(水が多いほど強く効く)
    pub lift_rate: f32,
    /// 蒸発率: 濡れ領域の水が 1 ステップに減る量
    pub evap_rate: f32,
    /// 顔料拡散率: 浮遊顔料が水の中をにじんで広がる速さ(1反復あたり。安定のため WGSL 側で 0.2 に制限)
    pub pigment_diffuse: f32,
    /// 顔料拡散の反復回数(1ステップあたり)。実効的なにじみ速度 = 拡散率 × 反復回数。
    /// 水だけの筆で描いた水路に顔料溜まりを接続したとき、色が水路へ広がる速さはここで稼ぐ
    pub diffuse_iters: u32,
    /// 選択中の顔料スロット(0..3)。塗る筆が注ぐ色は筆の中身(brush::load::BrushLoad)が決める
    pub brush_channel: u32,
    /// 発色の濃さ: 顔料濃度 → 被覆率(1-exp(-density·濃度))の係数(display.wgsl)
    pub pigment_density: f32,
    /// 紙ハイトの振幅: 水面勾配に足す紙の凹凸の強さ(水が紙の谷へ流れる → ストリーク)
    pub paper_amp: f32,
    /// 粒状化: 紙の凹部で吸着が強まる度合い(0=紙目の影響なし)
    pub paper_gran: f32,
    /// にじみ拡張の紙目変調: 濡れ前線が紙の谷を選んで進む度合い(0=一様に広がる)
    pub paper_wet: f32,
    /// FlowOutward の η: 濡れ領域の縁ほど水を除去する強さ(0=エッジダークニングなし)。
    /// 0 でパスごと省略。今の定式化では顔料が縁でなく中心へ寄るため使っておらず、
    /// エッジダークニングは乾燥時の dry_edge が担う
    pub edge_eta: f32,
    /// FlowOutward の濡れマスクぼかし半径(テクセル。縁と判定する帯の幅。WGSL 側で 1..8 に制限)
    pub edge_radius: u32,
    /// 筆圧→半径の効き。0=筆圧無効 / 1=筆圧に完全比例。
    /// 実効値 = 基準値 × mix(1, 筆圧^γ, 効き)。マウス(筆圧 1.0)では常に基準値のまま
    pub pressure_radius: f32,
    /// 筆圧→水量の効き(同上)
    pub pressure_water: f32,
    /// 筆圧→顔料量の効き(同上)
    pub pressure_pigment: f32,
    /// 筆圧の応答カーブ γ(筆圧^γ)。1=線形 / >1 で軽いタッチがより細く弱くなる
    pub pressure_gamma: f32,
    /// 乾燥シフト: 焼き込み時に顔料濃度へ掛ける係数。デジタルでは乾いても濃度を保つ(=1.0)。
    /// アナログ調に乾くと薄くする場合は <1 にする
    pub dry_shift: f32,
    /// 焼き込み時の粒状感ゲート: 紙の凹部で濃く/凸部で薄く定着する度合い(0=無効)。
    /// transfer.wgsl の paper_gran(描画中の吸着変調)とは独立に、乾く瞬間の紙目を強調する
    pub dry_gran: f32,
    /// 焼き込み時のエッジダークニング: 顔料の縁バンドで濃度を増す強さ(0=無効)。
    /// 縁バンドは顔料被覆率のぼかし残差(濡れマスク基準だと縁の濃度がゼロで効かない)。幅は edge_radius を共用
    pub dry_edge: f32,
    /// Wet the Layer: 再湿潤で全面に足す水量
    pub rewet_water: f32,
    /// ブラシツール([`WetTool::gpu_id`](crate::tool::WetTool::gpu_id)): 0=描画 / 1=リフト(削り) / 2=消去 / 3=吸い取り。
    /// splat.wgsl が分岐する
    pub tool: u32,
    /// リフトの強さ: 1 ストロークで沈着顔料を浮遊層へ戻す割合の基準値。
    /// 実効値は顔料の ω(剥がれにくさ)と紙ハイト(凸部ほど剥がれる)で変調される
    pub lift_strength: f32,
    /// レイヤー合成方式: 0=multiply(乗算)/ 1=KM(Kubelka-Munk の R/T 合成。km crate / display.wgsl)
    pub compose_mode: u32,
    /// ラスタ線画の種別: 0=鉛筆(グレー粒状線・紙ハイトで濃度変調・筆圧→濃さ)/
    /// 1=ペン(濃色スムーズ線・筆圧→太さ)/ 2=ハイライト(不透明白・筆圧→不透明度)。linesplat.wgsl の視覚分岐。
    /// 対象テクスチャ自体は bind group で選ぶ(流体は通らない)
    pub line_mode: u32,
    /// ラスタ消しゴム: 0=描画(蓄積)/ 1=減算。linesplat.wgsl が分岐する
    pub line_eraser: u32,
    /// 鉛筆の半径(テクセル)。水ブラシ(brush_radius)とは独立。筆圧で締められる
    pub pencil_radius: f32,
    /// 鉛筆の線の濃さ: 1パスで置くインク濃度の基準(筆圧で変調)
    pub pencil_strength: f32,
    /// 鉛筆の粒状感: 紙ハイトでインク濃度を変調する度合い(0=一様 / 1=山に強く乗る)
    pub pencil_gran: f32,
    /// ペンの半径(テクセル)。水ブラシ(brush_radius)とは独立。筆圧→太さ
    pub pen_radius: f32,
    /// ペンの線の濃さ: 1パスで置くインク濃度の基準(満量で掛かる)
    pub pen_strength: f32,
    /// 下書き(鉛筆)レイヤーの表示: 0=非表示 / 1=表示
    pub show_pencil: u32,
    /// 清書(ペン)レイヤーの表示: 0=非表示 / 1=表示
    pub show_pen: u32,
    /// 清書ペン線の透水率: 水の境界としての効きの強さ。
    /// 透水率 perm = 1 − line_block×ペン濃度 を ①拡散(diffuse)の隣接流束 ②にじみ拡張
    /// (velocity の wet_expand 蓄積)③速度場 に掛ける。ブラシの直接スプラットには掛けない
    /// (線を跨ぐ筆使いなら明示的に越えられる)。0 で境界なし
    pub line_block: f32,
    /// ハイライトの半径(テクセル)。不透明白ブラシ。筆圧で締められる
    pub highlight_radius: f32,
    /// ハイライトの不透明度基準: 1パスで置く白の不透明度(筆圧で変調)
    pub highlight_strength: f32,
    /// ハイライトレイヤーの表示: 0=非表示 / 1=表示。合成の最後に白を重ねる
    pub show_highlight: u32,
    /// アクティブタイル最適化: 0=無効(全面計算。A/B・不具合時の退避)/ 1=有効(濡れ+ブラシ近傍のタイルだけ計算)
    pub active_tiles: u32,
    /// 色の溶かし戻し: 塗るブラシが触れた沈着顔料を浮遊層へ戻す割合(coverage×筆圧で変調。
    /// リフトの弱い版で、ステイニング ω の顔料は (1−ω) で残る)。筆の色と下の色が
    /// 同じ浮遊層で混ざるので、置いた境界が馴染む。0=無効。
    /// 「置いた色が外へ広がる」挙動はこれではなく水の毛細管拡散(diffuse.wgsl の WATER_DIFFUSE / WATER_GAMMA)が担う
    pub paint_pickup: f32,
    /// 筆と紙の受け渡しの速さ: 1 splat で、筆と紙の濡れ具合の差(s_b − s_p)× 満タン水位 の
    /// この割合だけ水が動く(coverage × 筆圧(pressure_water)で変調)。筆が濡れていれば紙へ出て、
    /// 紙が濡れていれば筆へ入る。顔料は出るとき筆の濃さ、入るとき紙の浮遊顔料の濃さで一緒に動く
    pub brush_exchange: f32,
    /// 吸い取り(tool=3)の強さ: 1 splat で表面の自由水と浮遊顔料を取り除く割合
    /// (coverage×筆圧で変調)。浮遊顔料は水に乗っているだけなので水と同率で取れ、
    /// ω(染みつき)は関与しない。沈着顔料は紙に付いているので残る(剥がすのはリフト)
    pub absorb_rate: f32,
    /// 筆の腹の大きさ(px): 半径 BRUSH_REF_RADIUS の筆の満タンの腹だけで乾いた紙をこの長さ塗ると中身が半分になる。
    /// 腹の容量 = brush_hold × (r / BRUSH_REF_RADIUS)^brush_size_hold × CROSS_RATIO × r × 満タン水位 ÷ ln2
    /// (r = brush_radius、紙のセルの量の単位。SimParams::brush_length)。
    /// 腹は紙と直接は受け渡さず、穂先へ水を送る。0=減らない筆(紙から吸いもしない)
    pub brush_hold: f32,
    /// 削り(tool=1)の吸い取り: 1 splat で、浮かせた色ごと水を取り去る割合(coverage×筆圧で変調)。
    /// 浮かせるだけだと色は周りへ移るだけなので、その場から色を抜くために押さえて吸う。
    /// 0 = 浮かせるだけ(水だけの筆に近い)
    pub lift_blot: f32,
    /// 筆の穂先の大きさ(px): 満タンの穂先だけで乾いた紙をこの長さ塗ると穂先が半分になる(容量の式は腹と同じ)。
    /// 穂先は紙と受け渡し、腹から補充される。小さいほど、吸った色ですぐ満ちてその色を短く運ぶ
    pub brush_tip: f32,
    /// 腹から穂先へ送る時定数(秒): 腹が穂先より濡れていれば、濡れ具合の差をこの時間で約 63% 詰める。
    /// 一方向(穂先 → 腹へは戻さない)ので、吸った色は穂先にとどまる
    pub brush_refill_time: f32,
    /// 紙の谷への寄り: 浮遊顔料が水の中で紙の谷へ集まる強さ(顔料の γ と乗算。0=寄らない)。
    /// diffuse.wgsl の拡散流束に紙ハイトの差によるドリフトを足し、濡れている間に濃度が
    /// exp(−paper_drift×γ×紙ハイト) に向かう。γ の違う顔料を混ぜると、混ぜた色の比率が紙目で揺れる
    pub paper_drift: f32,
    /// 混ざりムラ: 浮遊顔料が水の中で数十 px 規模の斑へ集まる強さ(全顔料。0=ムラなし)。
    /// 紙テクスチャの g, b(paper.rs の generate_mottle)を顔料ごとに違う組み合わせで使うので、
    /// 混ぜた色の比率が場所で揺れる。濡れている間に効き、乾くと止まる
    pub mix_mottle: f32,
    /// 移流の補正(MacCormack): 0 = セミラグランジアン(毎ステップ少しぼける)/ 1 = 誤差補正つき
    /// (流れが作った筋をぼかさない)。間の値は補正を割合で掛ける(advect.wgsl)
    pub advect_sharp: f32,
    /// 白い紙への染み込みやすさ: 沈着顔料のない乾いたセルで、にじみ拡張(wet_expand)に掛ける倍率。
    /// 0 = 白い紙へは濡れ前線が進まない / 1 = 顔料の有無で差をつけない(velocity.wgsl)
    pub wick_bare: f32,
    /// 染み込みが最大になる沈着量: 乾いたセルの沈着顔料(4ch の和)がこの量に達すると、
    /// にじみ拡張が wet_expand そのままの速さになる。これより少ないと wick_bare との間を補間する
    pub wick_ref: f32,
    /// 色の縁のアンチエイリアス: 濡れマスクが二値で1テクセルの階段になる顔料の縁を、縁のテクセルに
    /// 覆いの割合を入れてなめらかにする強さ(0 = 階段のまま / 1 = 全量)。湿レイヤーは表示で、
    /// 乾いた層は合成キャッシュを焼くときに掛ける(display.wgsl、式は common.wgsl の edge_aa_conc)。
    /// シミュレーションの水と顔料には触れない
    pub edge_aa: f32,
    /// 清書ペンの手ぶれ補正(0〜1): ゆっくり描くときにペン先の位置と筆圧を遅れて追う平滑化の強さ。
    /// 0 = 入力点をそのまま曲線でつなぐだけ / 1 = 強く均す(線が遅れてついてくる)。
    /// ペンを離すと終点まで追いつく。生ポインタ点から CPU で計算するので
    /// (brush::LineSmoother)シェーダーは読まない
    pub pen_smooth: f32,
    /// 鉛筆レイヤーの消しゴムの半径(テクセル)。描く太さ(pencil_radius)とは別に持つ。筆圧で締められる
    pub pencil_eraser_radius: f32,
    /// 清書ペンレイヤーの消しゴムの半径(テクセル)。描く太さ(pen_radius)とは別に持つ
    pub pen_eraser_radius: f32,
    /// ハイライトレイヤーの消しゴムの半径(テクセル)。描く太さ(highlight_radius)とは別に持つ
    pub highlight_eraser_radius: f32,
    /// 清書ペンの手ぶれ補正を速く描くほど弱める強さ(0〜1。1€ フィルタの beta)。
    /// 0 = 速さによらず pen_smooth のまま。CPU 側(LineSmoother)だけが使う
    pub pen_smooth_speed: f32,
    /// 清書ペンの抜き(0〜1): ペンを離したあと遅れたペン先が終点へ追いつく区間で細らせる量。
    /// 0 = 細らせない / 1 = 終点で太さ 0。速く払うほど追いつき区間が長く、抜きも長い。
    /// CPU 側(LineSmoother)だけが使う
    pub pen_tail: f32,
    /// 塗る筆の顔料が接触で紙へ移る強さ(0〜)。濡れた紙に触れている間、穂先の色水が紙の色水より濃ければ、
    /// 濃さの差 × min(穂先, 紙の濡れ具合) × 満タン水位 × brush_exchange × これ だけ顔料が水と別に移る。
    /// 水の少ない濃い筆を濡れた所に置いても色がにじみ込む(たらし込み)。乾いた紙(濡れ具合 0)では 0
    pub brush_contact: f32,
    /// 太い筆ほど多く含み長く塗れる度合い(0〜)。穂先・腹の塗れる長さが
    /// brush_tip / brush_hold × (brush_radius / BRUSH_REF_RADIUS)^これ になる。
    /// 1 = 長さが半径に比例(容量 ∝ r²)。大きいキャンバスで画面上の太さを揃えた筆は画面上で同じ長さ塗れる。
    /// 0 = 太さによらず同じ長さ(容量 ∝ r)
    pub brush_size_hold: f32,
    /// uniform を 16 バイト境界に揃える詰め物(WGSL 側には書かない)
    #[serde(skip)]
    pub _pad: [f32; 1],
}

impl SimParams {
    /// 筆圧を反映した実効半径(splat.wgsl / linesplat.wgsl と同じ式)
    pub fn radius_at_base(&self, base: f32, pressure: f32) -> f32 {
        let p = pressure.clamp(0.0, 1.0).powf(self.pressure_gamma.max(0.01));
        let factor = 1.0 + (p - 1.0) * self.pressure_radius.clamp(0.0, 1.0);
        (base * factor).max(0.5)
    }

    /// 細い線でも1セルを太い線と同じくらいの回数なぞるよう、下限は 1 テクセルより細かく取る
    /// (粗いと紙が穂先の濡れ具合まで濡れきらず、細い線だけ薄くなる)
    pub fn splat_spacing(&self, base: f32, pressure: f32) -> f32 {
        (self.radius_at_base(base, pressure) * SPLAT_SPACING).max(0.25)
    }

    /// ラスタ線画の基準半径(筆圧前)。`mode` は line_mode。linesplat.wgsl の半径の選び方と同じ対応
    pub fn line_radius(&self, mode: u32, eraser: bool) -> f32 {
        match (mode, eraser) {
            (1, false) => self.pen_radius,
            (1, true) => self.pen_eraser_radius,
            (2, false) => self.highlight_radius,
            (2, true) => self.highlight_eraser_radius,
            (_, false) => self.pencil_radius,
            (_, true) => self.pencil_eraser_radius,
        }
    }

    pub fn line_radius_mut(&mut self, mode: u32, eraser: bool) -> &mut f32 {
        match (mode, eraser) {
            (1, false) => &mut self.pen_radius,
            (1, true) => &mut self.pen_eraser_radius,
            (2, false) => &mut self.highlight_radius,
            (2, true) => &mut self.highlight_eraser_radius,
            (_, false) => &mut self.pencil_radius,
            (_, true) => &mut self.pencil_eraser_radius,
        }
    }

    /// 0〜1。splat.wgsl の s_p と同じ式
    pub fn paper_wetness(&self, water: f32) -> f32 {
        let w_sat = self.brush_water * SAT_RATIO;
        if w_sat <= 0.0 {
            return 0.0;
        }
        (water / w_sat).clamp(0.0, 1.0)
    }

    pub fn line_base_radius(&self) -> f32 {
        self.line_radius(self.line_mode, self.line_eraser == 1)
    }

    /// 線画の1 splat がインクを置きうる splat 中心からの距離の上限(シミュのテクセル単位)。
    /// linesplat.wgsl は筆圧の効きを [0, 1] に丸めないので、効きが負でも半径が基準を超える分を含め、
    /// ペンの最小半径と縁の遷移帯(どちらもレンダ画素で 1 未満)の分として 1 を足す
    pub fn line_reach(&self) -> f32 {
        let factor = (1.0 - self.pressure_radius).max(1.0);
        (self.line_base_radius() * factor).max(1.0) + 1.0
    }

    pub fn radius_at(&self, pressure: f32) -> f32 {
        self.radius_at_base(self.brush_radius, pressure)
    }

    /// 半径 BRUSH_REF_RADIUS で測った室の大きさ(brush_tip / brush_hold)を、今のブラシ半径の筆が
    /// 満タンで乾いた紙を塗って半分になる長さ(テクセル)に直す(brush.wgsl の capacity と同じ式)
    pub fn brush_length(&self, half_length: f32) -> f32 {
        let base = self.brush_radius.max(0.5);
        half_length * (base / BRUSH_REF_RADIUS).powf(self.brush_size_hold.max(0.0))
    }

    /// 塗る筆が乾いた紙に1 splat 置いたとき、穂先の中身が減る割合の上限(splat.wgsl の受け渡しと同じ式)。
    /// 乾いた紙では出る水が穂先の濡れ具合に比例するので、濡れ具合に依らない割合になる
    pub fn brush_release_max(&self, pressure: f32) -> f32 {
        if self.brush_hold <= 0.0 || self.brush_tip <= 0.0 {
            return 0.0;
        }
        let p = pressure.clamp(0.0, 1.0).powf(self.pressure_gamma.max(0.01));
        let rate = self.brush_exchange * (1.0 + (p - 1.0) * self.pressure_water.clamp(0.0, 1.0));
        let r = self.radius_at(pressure);
        let base = self.brush_radius.max(0.5);
        // 出る水 = rate × s_t × 満タン水位 × 被覆の面積、穂先の容量 = 塗れる長さ × 幅 × 満タン水位 ÷ ln2
        let frac = rate * FOOTPRINT_RATIO * std::f32::consts::PI * r * r * std::f32::consts::LN_2
            / (self.brush_length(self.brush_tip) * CROSS_RATIO * base);
        frac.clamp(0.0, 1.0)
    }
}

impl Default for SimParams {
    fn default() -> Self {
        Self {
            brush_radius: 16.0,
            brush_water: 0.5,
            // 筆の勢いと速度減衰: 筆で押した色が流れて、筆の跡がうっすら帯として残る程度
            brush_velocity: 1.0,
            dt: 0.5,
            accel: 1.0,
            damping: 0.02,
            xi: 0.1,
            relax_iters: 16,
            vel_max: 1.0,
            display_mode: 0,
            display_gain: 1.0,
            brush_pigment: 0.11,
            deposit_rate: 0.05,
            // 毛細管モデル(note/05)では既存色が新しい塗りへ戻る経路が再浮遊→拡散だけなので
            // 脱着は速め。ステイニング ω の「剥がれない」個性はそのまま効く
            lift_rate: 0.1,
            // 水量 0.5 の塗りが約1分保つ値(0.0003×dt0.5×60刻み/秒 ≈ 0.009/秒)。
            // ステップは固定刻み(clock crate)で回るので、モニタの Hz には依らない
            evap_rate: 0.0003,
            // 実効 0.05(0.1×dt0.5)。流れが作った筆の跡を均しきらず、置いた境目は馴染む値。
            // 乾きかけで混ざらないのは水依存カーブ
            // (diffuse.wgsl の DIFFUSE_GAMMA)が担う。水の毛細管拡散(WATER_DIFFUSE)は
            // この値に依存しない=置いた色水の届く距離は変わらない
            pigment_diffuse: 0.1,
            diffuse_iters: 12,
            brush_channel: 0,
            pigment_density: 1.0,
            // 紙の質感再現は既定オフ。機構・テクスチャ・スライダーはあるので、値を上げれば効く
            paper_amp: 0.0,
            paper_gran: 0.0,
            paper_wet: 0.0,
            edge_eta: 0.0,
            edge_radius: 4,
            pressure_radius: 1.0,
            pressure_water: 0.0,
            pressure_pigment: 0.0,
            pressure_gamma: 1.0,
            dry_shift: 1.0,
            dry_gran: 0.0,
            dry_edge: 0.4,
            rewet_water: 0.5,
            tool: 0,
            lift_strength: 0.3,
            compose_mode: 1,
            line_mode: 0,
            line_eraser: 0,
            pencil_radius: 8.0,
            pencil_strength: 0.7,
            pencil_gran: 0.5,
            pen_radius: 4.0,
            pen_strength: 0.75, // 1本で濃く、別のストロークを重ねた所はさらに濃くなる
            show_pencil: 1,
            show_pen: 1,
            line_block: 0.0,
            highlight_radius: 6.0,
            highlight_strength: 0.85,
            show_highlight: 1,
            active_tiles: 1,
            paint_pickup: 0.2, // 筆が下の色を軽く溶かして混ぜる(ω が高い顔料は残る)
            brush_exchange: 0.3, // 1回なぞる間(筆跡が約 6 回重なる)に紙が筆の濡れ具合の 9 割近くまで濡れる
            absorb_rate: 0.5,    // ひとなでで水たまりの大半を回収できる強さ
            brush_hold: 500.0,   // 乾いた紙にキャンバス幅(512px)の線を1本引くと 6〜7 割まで減る
            lift_blot: 0.5,
            brush_tip: 80.0,         // 吸った色を 100px ほど運ぶ
            brush_refill_time: 0.05, // ふつうの速さ(300px/秒)で描いても穂先が 9 割近くを保つ
            // 濡れている間の顔料の寄り(diffuse.wgsl)。混ぜた色にうっすら色むらが残る程度
            paper_drift: 1.0,
            mix_mottle: 0.3,
            advect_sharp: 1.0,
            // 乾いた紙の上で、色を塗った所へだけ水がじわじわ染みていく。白い紙へは広がらない。
            // 0.05 では前線が数 px で止まり、その内側で色が均されて前線に段が残る。0.2 なら
            // 前線が 30〜40px 先まで進み、置いた色が遠いほど薄くなって下の色へ境界なく馴染む
            wet_expand: 0.2,
            wick_bare: 0.0,
            // 薄塗り(被覆率 5% 程度)でも十分に染みる量
            wick_ref: 0.05,
            edge_aa: 1.0,
            pen_smooth: 0.5,
            pencil_eraser_radius: 16.0,
            pen_eraser_radius: 10.0,
            highlight_eraser_radius: 12.0,
            pen_smooth_speed: 0.3,
            pen_tail: 0.5,
            brush_contact: 1.0,
            brush_size_hold: 1.0,
            _pad: [0.0; 1],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_at_pressure() {
        let mut params = SimParams {
            brush_radius: 20.0,
            pressure_radius: 1.0,
            pressure_gamma: 1.0,
            ..SimParams::default()
        };
        assert_eq!(params.radius_at(1.0), 20.0);
        assert_eq!(params.radius_at(0.5), 10.0);
        params.pressure_radius = 0.0;
        assert_eq!(params.radius_at(0.0), 20.0);
    }

    #[test]
    fn params_size_aligned() {
        assert_eq!(std::mem::size_of::<SimParams>() % 16, 0);
    }
}
