//! シミュレーション制御の型: SimParams(H2)と splat 入力。
//!
//! テクスチャ構成(いずれも rgba32float、ping-pong 2枚組):
//! - 水: r=水量 / g=速度x / b=速度y / a=濡れマスク(wet-area mask)
//! - 浮遊顔料(M1b): rgba の各チャンネル = 顔料1種(パレットの4スロット。pigment crate の Palette と対応)
//! - 沈着顔料(M1b): 同上。紙に定着した分で、移流しない
//!
//! 濡れマスクは筆が通ったセルで 1。水と顔料が動くのはマスク内だけで、
//! 乾いた紙との境界は壁として扱う(にじみがストローク領域の外へ広がらない)。
//! これに加えて紙ハイトテクスチャ(M1d、r32float 1枚。ping-pong しない静的な紙の凹凸。
//! 生成は paper.rs)があり、速度勾配・にじみ拡張・吸着の3箇所を変調する。
//! パス順序の正典は src/gpu/callback.rs の prepare():
//!   tilescan → tiledilate(アクティブタイル)→ splat(水+初速+顔料の注入)
//!   → [速度更新 → 発散緩和 × relax_iters → FlowOutward(edge_eta > 0 のとき)
//!   → 移流(水+浮遊顔料)→ 顔料+水の拡散 × diffuse_iters → 吸着/脱着+蒸発(transfer)] × sim_steps

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// キャンバスの格子寸法。シミュ格子(水・顔料・紙・乾燥レイヤー。アプリ側の座標・Splat の位置と半径は
/// すべてこの単位)と、レンダ格子(線画・書き出しの解像度)の2つを持つ。
/// レンダ格子はシミュ格子を両軸同じ比で拡大したもので、比 1 ならシミュ格子と同じ。
/// 実行時の値は GpuCanvas が持ち、作品ファイル(work.rs)とキャプチャ(capture.rs)にも書く
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasSpec {
    pub width: u32,
    pub height: u32,
    pub render_width: u32,
    pub render_height: u32,
}

/// キャンバス寸法(シミュ格子・レンダ格子とも)の上限
pub const CANVAS_MAX_SIDE: u32 = 8192;

impl CanvasSpec {
    /// レンダ格子 = シミュ格子(比 1)の仕様
    pub const fn same_grid(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            render_width: width,
            render_height: height,
        }
    }

    /// 正方形・比 1 の仕様
    pub const fn square(size: u32) -> Self {
        Self::same_grid(size, size)
    }

    /// GPU 資源を作れる仕様かを検査する。
    /// - シミュ幅は 64 の倍数(シミュ解像度の rgba8 スナップショット・r32float 線画の読み戻し行
    ///   = 幅×4 バイトが copy の 256B 整列を満たす)、シミュ高さは 16 の倍数(アクティブタイルの格子)
    /// - レンダ幅は 64 の倍数(レンダ解像度の読み戻し行の整列)
    /// - レンダ格子はシミュ格子を両軸同じ比(1 以上)で拡大したもの
    /// - どの辺も [`CANVAS_MAX_SIDE`] 以下
    pub fn validate(&self) -> Result<(), String> {
        let Self {
            width,
            height,
            render_width,
            render_height,
        } = *self;
        let label = self.label();
        if width == 0 || height == 0 {
            return Err(format!("キャンバス寸法が 0 です({label})"));
        }
        if [width, height, render_width, render_height]
            .iter()
            .any(|&v| v > CANVAS_MAX_SIDE)
        {
            return Err(format!(
                "キャンバス寸法が上限 {CANVAS_MAX_SIDE} を超えています({label})"
            ));
        }
        if !width.is_multiple_of(64) || !height.is_multiple_of(16) {
            return Err(format!(
                "シミュ格子の幅は 64・高さは 16 の倍数に限ります({label})"
            ));
        }
        if !render_width.is_multiple_of(64) {
            return Err(format!("レンダ格子の幅は 64 の倍数に限ります({label})"));
        }
        if render_width < width || render_height < height {
            return Err(format!(
                "レンダ格子はシミュ格子以上の寸法に限ります({label})"
            ));
        }
        if u64::from(render_width) * u64::from(height)
            != u64::from(render_height) * u64::from(width)
        {
            return Err(format!(
                "レンダ格子とシミュ格子の縦横比が一致しません({label})"
            ));
        }
        Ok(())
    }

    /// シミュ格子のテクセル数
    pub fn texels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// レンダ格子の画素数(線画テクスチャ1枚分)
    pub fn render_texels(&self) -> usize {
        self.render_width as usize * self.render_height as usize
    }

    /// レンダ格子 ÷ シミュ格子の比(両軸で等しい)
    pub fn render_scale(&self) -> f32 {
        self.render_width as f32 / self.width as f32
    }

    /// 表示用の寸法表記(比 1 は「幅×高さ」、比が 1 でなければレンダ格子も添える)
    pub fn label(&self) -> String {
        if self.render_width == self.width && self.render_height == self.height {
            format!("{}×{}", self.width, self.height)
        } else {
            format!(
                "{}×{} → {}×{}",
                self.width, self.height, self.render_width, self.render_height
            )
        }
    }
}

/// 新規キャンバスで選べる名前つきの仕様
#[derive(Clone, Copy, Debug)]
pub struct CanvasPreset {
    pub name: &'static str,
    pub spec: CanvasSpec,
    /// 紙の判の横幅(mm)。書き出しの解像度(PNG の pHYs)をレンダ格子の幅 ÷ これで決める。
    /// 判に対応しない試行錯誤用の正方形は None
    pub paper_width_mm: Option<f32>,
}

/// 新規キャンバスの選択肢。正方形は試行錯誤用(512² が既定)と「広い紙」用。
/// A6 縦(シミュ 768×1088 → レンダ 1152×1632)と A4 縦(シミュ 1664×2352 → レンダ 2496×3528、
/// 書き出し約 302dpi)はレンダ格子が比 1.5 で、縦横比を 1:√2 に寄せている(シミュ格子はタイルの 16 の倍数)
pub const CANVAS_PRESETS: [CanvasPreset; 5] = [
    CanvasPreset {
        name: "正方形 512",
        spec: CanvasSpec::square(512),
        paper_width_mm: None,
    },
    CanvasPreset {
        name: "正方形 1024",
        spec: CanvasSpec::square(1024),
        paper_width_mm: None,
    },
    CanvasPreset {
        name: "正方形 2048",
        spec: CanvasSpec::square(2048),
        paper_width_mm: None,
    },
    CanvasPreset {
        name: "A6 縦",
        spec: CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        },
        paper_width_mm: Some(105.0),
    },
    CanvasPreset {
        name: "A4 縦",
        spec: CanvasSpec {
            width: 1664,
            height: 2352,
            render_width: 2496,
            render_height: 3528,
        },
        paper_width_mm: Some(210.0),
    },
];

/// 書き出し画像の解像度(1 メートルあたりの画素数、両軸共通)。仕様が判のある選択肢と一致すれば
/// レンダ格子の幅 ÷ 紙の横幅、そうでなければ None(解像度を書かない)
pub fn print_pixels_per_meter(spec: &CanvasSpec) -> Option<u32> {
    let preset = CANVAS_PRESETS.iter().find(|p| p.spec == *spec)?;
    let width_mm = preset.paper_width_mm?;
    Some((spec.render_width as f32 * 1000.0 / width_mm).round() as u32)
}

/// 起動時のキャンバス。試行錯誤は軽い 512² で回す(反復速度の原則 = docs/design.md §1)
pub const DEFAULT_CANVAS: CanvasSpec = CANVAS_PRESETS[0].spec;

/// 1フレームで GPU に送る splat の上限(storage buffer の固定長。32B × 8192 = 256KB)。
/// 1回のポインタ移動の補間数はキャンバス対角 / 最小間隔 0.5(2048² で約 5800、A4 縦で約 5800)以下なので、
/// 通常の描画では届かない。超えた分は gpu/callback.rs が警告ログを出して切り捨てる
pub const MAX_SPLATS: usize = 8192;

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

/// 全シミュレーションパラメータの唯一の置き場(H2)。
/// フィールドを足したら: ①ここに1行 ②src/app/ui/ の該当パネルにスライダー1行 ③common.wgsl の struct に1行
/// (名前・順序・型の一致は tests/sim_params_layout.rs が検査する)。
/// メモリレイアウトは WGSL の uniform 規則(16 バイト整列)に合わせること。
/// 全体サイズは 16 の倍数を保つ(71 フィールド + 末尾の #[serde(skip)] な _pad: [f32; 1] = 288B。
/// 次に足すときは _pad を1つずつ実フィールドへ置き換え、使い切ったら末尾に _pad: [f32; 3] を置き直して
/// 16B 境界を保つ。_pad は WGSL 側には書かない。手順は docs/parameters.md §11)。
/// serde(default): プリセット(H3)にないフィールドは Default 値で埋める
/// (パラメータを増やしても古い JSON が読めるように)。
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
    /// デバッグ表示モード(H4): 0=通常 / 1=水量ヒートマップ / 2=速度場 / 3=湿りオーバーレイ /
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
    /// 選択中の顔料スロット(0..3 = パレットの4スロット)。色をつくるの対象。
    /// 塗る筆が注ぐ色は筆の中身(load.rs の BrushLoad)が決める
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
    /// 既定 0 = パスごと省略(ゼロコスト)。今の定式化では顔料が縁でなく中心へ寄るため使っていない。
    /// エッジダークニングは乾燥時の dry_edge が担う
    pub edge_eta: f32,
    /// FlowOutward の濡れマスクぼかし半径(テクセル。縁と判定する帯の幅。WGSL 側で 1..8 に制限)
    pub edge_radius: u32,
    /// 筆圧→半径の効き(M1.5)。0=筆圧無効 / 1=筆圧に完全比例。
    /// 実効値 = 基準値 × mix(1, 筆圧^γ, 効き)。マウス(筆圧 1.0)では常に基準値のまま
    pub pressure_radius: f32,
    /// 筆圧→水量の効き(同上)
    pub pressure_water: f32,
    /// 筆圧→顔料量の効き(同上)
    pub pressure_pigment: f32,
    /// 筆圧の応答カーブ γ(筆圧^γ)。1=線形 / >1 で軽いタッチがより細く弱くなる
    pub pressure_gamma: f32,
    /// 乾燥シフト(M2): 焼き込み時に顔料濃度へ掛ける係数。デジタルでは乾いても濃度を保つ(=1.0)。
    /// アナログ調に乾くと薄くする場合は <1 にする
    pub dry_shift: f32,
    /// 焼き込み時の粒状感ゲート(M2): 紙の凹部で濃く/凸部で薄く定着する度合い(0=無効)。
    /// transfer.wgsl の paper_gran(描画中の吸着変調)とは独立に、乾く瞬間の紙目を強調する
    pub dry_gran: f32,
    /// 焼き込み時のエッジダークニング(M2): 顔料の縁バンドで濃度を増す強さ(0=無効)。
    /// Curtis のエッジダークニングは乾燥時に起こる現象なので定着パスで掛ける。
    /// 縁バンドは顔料被覆率のぼかし残差(濡れマスク基準だと縁の濃度がゼロで効かない)
    /// (M1d の FlowOutward = シミュレーション中の縁への移流とは別方式。縁バンド幅は edge_radius を共用)
    pub dry_edge: f32,
    /// Wet the Layer(M2): 再湿潤で全面に足す水量
    pub rewet_water: f32,
    /// ブラシツール: 0=描画 / 1=リフト(削り) / 2=消去 / 3=吸い取り。
    /// splat.wgsl が分岐する。
    /// 描画 = 筆の中身を置く。水だけの筆(顔料 0)なら水を置いて下の色を溶かす(先濡らし・ぼかし)。空の筆(水 0)は紙に何も置かず、濡れた所の色水を吸うだけ。
    /// リフト = 沈着顔料を浮遊層へ戻して縁へ流す(ステイニング顔料は ω で残る)。
    /// 消去 = 湿レイヤーの水・顔料・濡れマスクを機械的にゼロへ(紙の白まで戻す完全消去)。
    /// 吸い取り = 乾いた筆で表面の自由水と浮遊顔料を取り除く(absorb_rate)
    pub tool: u32,
    /// リフトの強さ(M3): 1 ストロークで沈着顔料を浮遊層へ戻す割合の基準値。
    /// 実効値は顔料の ω(剥がれにくさ)と紙ハイト(凸部ほど剥がれる)で変調される
    pub lift_strength: f32,
    /// レイヤー合成方式(M3): 0=multiply(M2 の乗算)/ 1=KM(Kubelka-Munk の R/T 合成)。
    /// KM は各乾燥/湿レイヤーを白地・黒地に置いた発色から R,T を導き下から光学合成する
    /// (km crate / display.wgsl 参照)。H5 のストローク再生で multiply と A/B 比較できる。
    pub compose_mode: u32,
    /// ラスタ線画(M4.5a)の種別: 0=鉛筆(グレー粒状線・紙ハイトで濃度変調・筆圧→濃さ)/
    /// 1=ペン(濃色スムーズ線・筆圧→太さ)/ 2=ハイライト(不透明白・筆圧→不透明度)。linesplat.wgsl の視覚分岐。
    /// 対象テクスチャ自体は bind group で選ぶ(流体は通らない)
    pub line_mode: u32,
    /// ラスタ消しゴム(M4.5a): 0=描画(蓄積)/ 1=減算。linesplat.wgsl が分岐する
    pub line_eraser: u32,
    /// 鉛筆の半径(M4.5a、テクセル)。水ブラシ(brush_radius)とは独立。筆圧で締められる
    pub pencil_radius: f32,
    /// 鉛筆の線の濃さ(M4.5a): 1パスで置くインク濃度の基準(筆圧で変調)
    pub pencil_strength: f32,
    /// 鉛筆の粒状感(M4.5a): 紙ハイトでインク濃度を変調する度合い(0=一様 / 1=山に強く乗る)
    pub pencil_gran: f32,
    /// ペンの半径(M4.5a、テクセル)。水ブラシ(brush_radius)とは独立。筆圧→太さ
    pub pen_radius: f32,
    /// ペンの線の濃さ(M4.5a): 1パスで置くインク濃度の基準(満量で掛かる)
    pub pen_strength: f32,
    /// 下書き(鉛筆)レイヤーの表示(M4.5a): 0=非表示 / 1=表示。display.wgsl が合成時に参照
    pub show_pencil: u32,
    /// 清書(ペン)レイヤーの表示(M4.5a): 0=非表示 / 1=表示
    pub show_pen: u32,
    /// 清書ペン線の透水率(M4.5b): 水の境界としての効きの強さ。
    /// 透水率 perm = 1 − line_block×ペン濃度 を ①拡散(diffuse)の隣接流束 ②にじみ拡張
    /// (velocity の wet_expand 蓄積)③速度場 に掛ける。ブラシの直接スプラットには掛けない
    /// (線を跨ぐ筆使いなら明示的に越えられる)。0 で境界なし
    pub line_block: f32,
    /// ハイライトの半径(M4.5c、テクセル)。不透明白ブラシ。筆圧で締められる
    pub highlight_radius: f32,
    /// ハイライトの不透明度基準(M4.5c): 1パスで置く白の不透明度(筆圧で変調)
    pub highlight_strength: f32,
    /// ハイライトレイヤーの表示(M4.5c): 0=非表示 / 1=表示。合成の最後に白を重ねる
    pub show_highlight: u32,
    /// アクティブタイル最適化(M6): 0=無効(全面計算)/ 1=有効(濡れ+ブラシ近傍のタイルだけ計算)。
    /// tilescan/tiledilate が濡れ面積+ブラシからタイル有効フラグを作り、各シミュパスは非アクティブな
    /// タイルを素通しして計算を省く。0 で全面計算(A/B・不具合時の退避)
    pub active_tiles: u32,
    /// 色の溶かし戻し: 塗るブラシが触れた沈着顔料を浮遊層へ戻す割合(coverage×筆圧で変調。
    /// リフトの弱い版で、ステイニング ω の顔料は (1−ω) で残る)。筆の色と下の色が
    /// 同じ浮遊層で混ざるので、置いた境界が馴染む。0=無効
    ///
    /// なお「置いた色が外へ広がる」挙動はパラメータではなく水の毛細管拡散
    /// (diffuse.wgsl の WATER_DIFFUSE / WATER_GAMMA 定数、note/05)が担う:
    /// 広がる距離は紙を濡らす水位(brush_water)と、置いたままの筆が流し続ける水で決まる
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
    /// (paint_core::brush::LineSmoother)シェーダーは読まない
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
    /// 任意の基準半径に筆圧を反映した実効半径(splat.wgsl / linesplat.wgsl と同じ式)。
    /// 水ブラシは brush_radius、ラスタ線画は pencil_radius / pen_radius を base に渡す
    pub fn radius_at_base(&self, base: f32, pressure: f32) -> f32 {
        let p = pressure.clamp(0.0, 1.0).powf(self.pressure_gamma.max(0.01));
        let factor = 1.0 + (p - 1.0) * self.pressure_radius.clamp(0.0, 1.0);
        (base * factor).max(0.5)
    }

    /// ストローク補間のサンプル間隔(実効半径 × SPLAT_SPACING)。細い線でも1セルを筆が
    /// 太い線と同じくらいの回数なぞるよう下限は 1 テクセルより細かく取る(粗いと紙が穂先の
    /// 濡れ具合まで濡れきらず、細い線だけ薄くなる)
    pub fn splat_spacing(&self, base: f32, pressure: f32) -> f32 {
        (self.radius_at_base(base, pressure) * SPLAT_SPACING).max(0.25)
    }

    /// ラスタ線画の基準半径(筆圧前)。`mode` は line_mode(0=鉛筆 / 1=ペン / 2=ハイライト)、
    /// `eraser` なら同じレイヤーの消しゴムの半径。linesplat.wgsl の半径の選び方と同じ対応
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

    /// line_radius と同じ対応で書き込み先を返す(太さのスライダー・Ctrl+Alt+ドラッグ用)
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

    /// 紙の濡れ具合(0〜1) = 水位 ÷ 満タン水位(brush_water × SAT_RATIO)。splat.wgsl の s_p と同じ式
    pub fn paper_wetness(&self, water: f32) -> f32 {
        let w_sat = self.brush_water * SAT_RATIO;
        if w_sat <= 0.0 {
            return 0.0;
        }
        (water / w_sat).clamp(0.0, 1.0)
    }

    /// 線画ツール(line_mode / line_eraser)の基準半径(linesplat.wgsl と同じ選び方)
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

    /// 水ブラシの実効半径
    pub fn radius_at(&self, pressure: f32) -> f32 {
        self.radius_at_base(self.brush_radius, pressure)
    }

    /// 塗る筆が乾いた紙に1 splat 置いたとき、穂先の中身が減る割合の上限(splat.wgsl の受け渡しと同じ式)。
    /// 乾いた紙(s_p = 0)では出る水が穂先の濡れ具合に比例するので、濡れ具合に依らない割合になる。
    /// 実際は先に置いた splat で紙が濡れている分と、腹からの補充の分だけ少ない。
    /// BrushFrame::drag がフレーム内の残りの予測に使う
    /// 半径 BRUSH_REF_RADIUS で測った室の大きさ(brush_tip / brush_hold)を、今のブラシ半径の筆が
    /// 満タンで乾いた紙を塗って半分になる長さ(テクセル)に直す(brush.wgsl の capacity と同じ式)
    pub fn brush_length(&self, half_length: f32) -> f32 {
        let base = self.brush_radius.max(0.5);
        half_length * (base / BRUSH_REF_RADIUS).powf(self.brush_size_hold.max(0.0))
    }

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
            // ステップは固定刻み(paint_core::clock)で回るので、モニタの Hz には依らない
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
            compose_mode: 1, // 既定は KM。0 で multiply
            line_mode: 0,    // 既定は鉛筆
            line_eraser: 0,
            pencil_radius: 8.0, // 鉛筆は柔らかめの中細
            pencil_strength: 0.7,
            pencil_gran: 0.5,
            pen_radius: 4.0,    // ペンは細く硬い線
            pen_strength: 0.75, // 1本で濃く、別のストロークを重ねた所はさらに濃くなる
            show_pencil: 1,
            show_pen: 1,
            line_block: 0.0, // M4.5b: 既定は境界なし(明示的に上げると水が越えにくくなる)
            highlight_radius: 6.0, // M4.5c: ハイライトは中太
            highlight_strength: 0.85, // M4.5c: 白の不透明度
            show_highlight: 1,
            active_tiles: 1,   // M6: 既定で有効(濡れ面積に比例。0 で全面計算へ戻せる)
            paint_pickup: 0.2, // 筆が下の色を軽く溶かして混ぜる(ω が高い顔料は残る)
            brush_exchange: 0.3, // 1回なぞる間(筆跡が約 6 回重なる)に紙が筆の濡れ具合の 9 割近くまで濡れる
            absorb_rate: 0.5,    // 吸い取り: ひとなでで水たまりの大半を回収できる強さ
            brush_hold: 500.0,   // 乾いた紙にキャンバス幅(512px)の線を1本引くと 6〜7 割まで減る
            lift_blot: 0.5,      // 削り: 吸い取りツールと同じ強さで押さえる
            brush_tip: 80.0,     // 吸った色を 100px ほど運ぶ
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

/// ストローク上の1点。WGSL 側の Splat と同レイアウト(32 バイト)。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Splat {
    /// テクセル座標
    pub pos: [f32; 2],
    /// ストローク方向の単位ベクトル(初速の向き。ストローク始点は 0)
    pub vel: [f32; 2],
    /// 筆圧(マウスは 1.0。ペンは egui Touch の force)
    pub pressure: f32,
    /// 置いたまま(feed)フラグ: 1 = 塗る筆を置いたまま動かない間に毎フレーム積む splat。
    /// 筆と紙の受け渡しは同じ式で、初速は与えず、色の溶かし戻しを弱める(splat.wgsl)
    pub feed: f32,
    /// 塗る筆の中身のうち、この splat を置く時点で残っている割合の予測(受け渡しの塊の頭の中身に対する比)。
    /// 乾いた紙に置いた場合 = 最も減った場合で見積もる(load.rs の BrushFrame::drag)。塗る筆以外は使わない
    pub scale: f32,
    /// 受け渡しの塊の頭の印: 1 = この splat から新しい塊(GPU はその前までの受け渡しを穂先へ集計してから置く。
    /// BrushFrame::drag が付け、GpuCanvas::encode_frame が読む)。シェーダーは読まない
    pub chunk: f32,
}

impl Splat {
    pub fn new(pos: [f32; 2], vel: [f32; 2], pressure: f32) -> Self {
        Self {
            pos,
            vel,
            pressure,
            feed: 0.0,
            scale: 1.0,
            chunk: 0.0,
        }
    }

    /// 置いたままの splat: 塗る筆を置いたまま動かないフレームに1つ積む(初速なし)
    pub fn feed_at(pos: [f32; 2], pressure: f32) -> Self {
        Self {
            feed: 1.0,
            ..Self::new(pos, [0.0, 0.0], pressure)
        }
    }
}

/// splat storage buffer の先頭 16 バイト
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SplatHeader {
    /// splat 数(splat.wgsl / linesplat.wgsl が読む)
    pub count: u32,
    /// 流体へ流す splat 数(tilescan.wgsl のブラシ近傍判定が読む)。線画ツールのフレームは 0
    /// (splat は線画テクスチャにだけ描かれ、流体のタイルを立てる必要がない)
    pub fluid_count: u32,
    /// brush.wgsl が腹から穂先へ補充する時間(秒。前回の brush パスからの経過)
    pub brush_dt: f32,
    /// 線画パスの dispatch 原点(レンダ格子の 8×8 workgroup 単位。下位 16bit = x / 上位 16bit = y)。
    /// linesplat.wgsl が global_invocation_id に足す。[`LineDispatch::packed_origin`]
    pub line_origin: u32,
}

/// 線画パス(linesplat.wgsl)の dispatch 範囲。レンダ格子を 8×8 の workgroup で数える
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineDispatch {
    /// 左上の workgroup(x, y)
    pub origin: [u32; 2],
    /// 横・縦の workgroup 数
    pub groups: [u32; 2],
}

impl LineDispatch {
    /// linesplat.wgsl の @workgroup_size の1辺
    pub const WORKGROUP: u32 = 8;

    /// レンダ格子の全面
    pub fn full(spec: &CanvasSpec) -> Self {
        Self {
            origin: [0, 0],
            groups: [
                spec.render_width.div_ceil(Self::WORKGROUP),
                spec.render_height.div_ceil(Self::WORKGROUP),
            ],
        }
    }

    /// `splats` の足跡(位置 ± [`SimParams::line_reach`])を覆うレンダ格子の範囲。
    /// 足跡の外の画素は linesplat.wgsl で値が変わらないので、この範囲だけ回せば全面と同じ線になる。
    /// splat が無いか足跡がキャンバスの外なら None
    pub fn covering(spec: &CanvasSpec, params: &SimParams, splats: &[Splat]) -> Option<Self> {
        let reach = params.line_reach();
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for s in splats {
            for a in 0..2 {
                lo[a] = lo[a].min(s.pos[a] - reach);
                hi[a] = hi[a].max(s.pos[a] + reach);
            }
        }
        if splats.is_empty() || !(lo[0] <= hi[0] && lo[1] <= hi[1]) {
            return None;
        }
        let scale = spec.render_scale();
        let size = [spec.render_width, spec.render_height];
        let mut origin = [0; 2];
        let mut groups = [0; 2];
        for a in 0..2 {
            // 画素 i の中心はシミュ座標 (i + 0.5) / scale。1画素の余白を足して端の丸めを吸収する
            let first = ((lo[a] * scale).floor() - 1.0).max(0.0);
            let last = ((hi[a] * scale).ceil() + 1.0).min(size[a] as f32);
            if first >= last {
                return None;
            }
            let g0 = first as u32 / Self::WORKGROUP;
            let g1 = (last as u32).div_ceil(Self::WORKGROUP);
            origin[a] = g0;
            groups[a] = g1 - g0;
        }
        Some(Self { origin, groups })
    }

    /// [`SplatHeader::line_origin`] に書く値
    pub fn packed_origin(&self) -> u32 {
        self.origin[0] | (self.origin[1] << 16)
    }

    /// レンダ格子の画素の範囲 `lo..hi`(軸ごと)を覆う範囲。キャンバスの外なら None
    fn covering_pixels(spec: &CanvasSpec, lo: [f32; 2], hi: [f32; 2]) -> Option<Self> {
        let size = [spec.render_width, spec.render_height];
        let mut origin = [0; 2];
        let mut groups = [0; 2];
        for a in 0..2 {
            let first = lo[a].floor().max(0.0);
            let last = hi[a].ceil().min(size[a] as f32);
            if first >= last {
                return None;
            }
            let g0 = first as u32 / Self::WORKGROUP;
            let g1 = (last as u32).div_ceil(Self::WORKGROUP);
            origin[a] = g0;
            groups[a] = g1 - g0;
        }
        Some(Self { origin, groups })
    }
}

/// 線画の範囲の変形(拡大縮小・移動・回転): 矩形 `src` の中身を切り取り、矩形 `dst` へ引き伸ばして、
/// `dst` の中心まわりに `angle` だけ回して置く。矩形は [min_x, min_y, max_x, max_y](シミュのテクセル座標)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineTransform {
    pub src: [f32; 4],
    pub dst: [f32; 4],
    /// 回転角(ラジアン)。点 (x, y) を (x·cos − y·sin, x·sin + y·cos) へ写す向き
    /// (y が下向きの座標なので、画面では正が時計回り)
    pub angle: f32,
}

/// linexform.wgsl の storage buffer(48 バイト)。矩形はレンダ格子の画素の座標
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LineTransformHeader {
    pub src: [f32; 4],
    pub dst: [f32; 4],
    /// dispatch の左上の画素。linexform.wgsl が global_invocation_id に足す
    pub origin: [u32; 2],
    /// 回転角の (cos, sin)
    pub rot: [f32; 2],
}

impl LineTransform {
    /// 移動だけ(大きさを変えない)とみなす大きさの差(レンダ格子の画素)
    const MOVE_EPS: f32 = 1e-3;

    /// レンダ格子の画素の座標に直した (src, dst)。src は画素の境界に丸め(切り口が画素に揃い、
    /// 動かさない変形が元の絵と一致する)、dst は丸めた src を同じ写像で写す。
    /// 大きさを変えない移動は移動量も画素の整数にして、線を補間でぼかさない
    pub fn pixel_rects(&self, spec: &CanvasSpec) -> ([f32; 4], [f32; 4]) {
        let scale = spec.render_scale();
        let raw_src = self.src.map(|v| v * scale);
        let raw_dst = self.dst.map(|v| v * scale);
        let src = raw_src.map(f32::round);
        let mut dst = [0.0; 4];
        for a in 0..2 {
            let (s0, s1, d0, d1) = (raw_src[a], raw_src[a + 2], raw_dst[a], raw_dst[a + 2]);
            if ((d1 - d0) - (s1 - s0)).abs() < Self::MOVE_EPS {
                let shift = (d0 - s0).round();
                dst[a] = src[a] + shift;
                dst[a + 2] = src[a + 2] + shift;
            } else {
                let k = (d1 - d0) / (s1 - s0);
                dst[a] = d0 + (src[a] - s0) * k;
                dst[a + 2] = d1 + (src[a + 2] - s1) * k;
            }
        }
        (src, dst)
    }

    /// 回した dst の四隅(レンダ格子の画素の座標)
    fn rotated_corners(dst: &[f32; 4], rot: [f32; 2]) -> [[f32; 2]; 4] {
        let center = [(dst[0] + dst[2]) * 0.5, (dst[1] + dst[3]) * 0.5];
        let half = [(dst[2] - dst[0]) * 0.5, (dst[3] - dst[1]) * 0.5];
        [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[sx, sy]: [f32; 2]| {
            let (x, y) = (sx * half[0], sy * half[1]);
            [
                center[0] + x * rot[0] - y * rot[1],
                center[1] + x * rot[1] + y * rot[0],
            ]
        })
    }

    /// linexform.wgsl に渡すヘッダと dispatch 範囲(src と、回した dst を覆う範囲)。
    /// どちらかの矩形が潰れているか、範囲がキャンバスの外なら None(絵は変わらない)
    pub fn dispatch(&self, spec: &CanvasSpec) -> Option<(LineTransformHeader, LineDispatch)> {
        let (src, dst) = self.pixel_rects(spec);
        let valid = |r: &[f32; 4]| r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1];
        if !valid(&src) || !valid(&dst) {
            return None;
        }
        if !self.angle.is_finite() {
            return None;
        }
        // 回さない変形は cos = 1・sin = 0 ちょうどにして、画素の座標を誤差なく写す
        let rot = if self.angle == 0.0 {
            [1.0, 0.0]
        } else {
            [self.angle.cos(), self.angle.sin()]
        };
        let (mut lo, mut hi) = ([src[0], src[1]], [src[2], src[3]]);
        for corner in Self::rotated_corners(&dst, rot) {
            for a in 0..2 {
                lo[a] = lo[a].min(corner[a]);
                hi[a] = hi[a].max(corner[a]);
            }
        }
        let range = LineDispatch::covering_pixels(spec, lo, hi)?;
        let header = LineTransformHeader {
            src,
            dst,
            origin: range.origin.map(|g| g * LineDispatch::WORKGROUP),
            rot,
        };
        Some((header, range))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 範囲の変形の画素座標: 動かさない変形は src と dst が一致し、移動は画素の整数だけずれ、
    /// 拡大縮小は丸めた src を同じ写像で写す
    #[test]
    fn line_transform_pixel_rects() {
        let a6 = CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        };
        let src = [10.3, 20.2, 50.9, 61.1];
        let same = LineTransform {
            src,
            dst: src,
            angle: 0.0,
        };
        let (s, d) = same.pixel_rects(&a6);
        assert_eq!(s, [15.0, 30.0, 76.0, 92.0]);
        assert_eq!(s, d);

        let moved = LineTransform {
            src,
            dst: [13.5, 20.2, 54.1, 61.1],
            angle: 0.0,
        };
        let (s, d) = moved.pixel_rects(&a6);
        assert_eq!(d, [s[0] + 5.0, s[1], s[2] + 5.0, s[3]]);

        // 左上を止めて半分に縮める: 丸めた src の左上が dst の左上に写り、大きさは半分
        let half = LineTransform {
            src: [10.0, 20.0, 50.0, 60.0],
            dst: [10.0, 20.0, 30.0, 40.0],
            angle: 0.0,
        };
        let (s, d) = half.pixel_rects(&a6);
        assert_eq!(s, [15.0, 30.0, 75.0, 90.0]);
        assert_eq!(d, [15.0, 30.0, 45.0, 60.0]);
    }

    /// 範囲の変形の dispatch は src と dst の両方を覆い、潰れた矩形・キャンバスの外は回さない
    #[test]
    fn line_transform_dispatch() {
        let spec = CanvasSpec::square(512);
        let t = LineTransform {
            src: [100.0, 100.0, 140.0, 140.0],
            dst: [300.0, 20.0, 380.0, 100.0],
            angle: 0.0,
        };
        let (header, range) = t.dispatch(&spec).unwrap();
        assert_eq!(range.origin, [12, 2]);
        assert_eq!(range.groups, [36, 16]);
        assert_eq!(header.origin, [96, 16]);
        assert_eq!(header.src, t.src);
        assert_eq!(header.dst, t.dst);
        assert_eq!(header.rot, [1.0, 0.0]);

        // 45° 回すと dst の対角(80√2 ≒ 113)の幅まで広がる
        let turned = LineTransform {
            angle: std::f32::consts::FRAC_PI_4,
            ..t
        };
        let (header, range) = turned.dispatch(&spec).unwrap();
        assert!((header.rot[0] - header.rot[1]).abs() < 1e-6);
        assert_eq!(range.origin, [12, 0]);
        assert_eq!(range.groups, [38, 18]);

        let flat = LineTransform {
            src: [100.0, 100.0, 100.2, 140.0],
            ..t
        };
        assert_eq!(flat.dispatch(&spec), None);
        let outside = LineTransform {
            src: [600.0, 600.0, 640.0, 640.0],
            dst: [700.0, 600.0, 740.0, 640.0],
            angle: 0.0,
        };
        assert_eq!(outside.dispatch(&spec), None);
    }

    /// 筆圧→半径マッピング(M1.5): 筆圧 1.0(マウス)は常に基準半径、
    /// 効き 1.0 + γ=1 で完全比例、効き 0 で筆圧を無視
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

    /// SimParams は WGSL uniform 規則(16 バイト整列)に合わせてサイズが 16 の倍数
    #[test]
    fn params_size_aligned() {
        assert_eq!(std::mem::size_of::<SimParams>() % 16, 0);
    }

    /// Splat は WGSL の storage 配列要素と同じ 32 バイト(f32 × 8)
    #[test]
    fn splat_layout() {
        assert_eq!(std::mem::size_of::<Splat>(), 32);
        assert_eq!(std::mem::offset_of!(Splat, scale), 24);
    }

    /// 選択肢はすべて GPU 資源を作れる仕様
    #[test]
    fn canvas_presets_are_valid() {
        for preset in CANVAS_PRESETS {
            assert_eq!(preset.spec.validate(), Ok(()), "{}", preset.name);
        }
        assert_eq!(DEFAULT_CANVAS, CanvasSpec::square(512));
    }

    /// A4 縦の書き出しは約 302dpi、判のない正方形は解像度を書かない
    #[test]
    fn print_resolution_follows_paper_width() {
        let a4 = CANVAS_PRESETS.iter().find(|p| p.name == "A4 縦").unwrap();
        assert_eq!([a4.spec.render_width, a4.spec.render_height], [2496, 3528]);
        assert_eq!(a4.spec.render_scale(), 1.5);
        let ppm = print_pixels_per_meter(&a4.spec).unwrap();
        let dpi = ppm as f32 * 0.0254;
        assert!((301.0..303.0).contains(&dpi), "{dpi}");
        assert_eq!(print_pixels_per_meter(&CanvasSpec::square(512)), None);
        // 選択肢にない仕様(作品から読んだ寸法など)も書かない
        assert_eq!(
            print_pixels_per_meter(&CanvasSpec::same_grid(1664, 2352)),
            None
        );
    }

    /// ヘッダは WGSL の SplatBuffer の先頭 16 バイトと同じ並び
    #[test]
    fn splat_header_layout() {
        assert_eq!(std::mem::size_of::<SplatHeader>(), 16);
        assert_eq!(std::mem::offset_of!(SplatHeader, line_origin), 12);
    }

    /// 線画の dispatch 範囲は splat の足跡を覆い、レンダ格子に収まる
    #[test]
    fn line_dispatch_covers_footprint() {
        let spec = CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        };
        let params = SimParams {
            line_mode: 1,
            pen_radius: 4.0,
            ..SimParams::default()
        };
        let splats = [
            Splat::new([100.0, 200.0], [1.0, 0.0], 1.0),
            Splat::new([140.0, 210.0], [1.0, 0.0], 1.0),
        ];
        let d = LineDispatch::covering(&spec, &params, &splats).unwrap();
        let w = LineDispatch::WORKGROUP;
        let reach = params.line_reach();
        let (x0, y0) = (d.origin[0] * w, d.origin[1] * w);
        let (x1, y1) = (x0 + d.groups[0] * w, y0 + d.groups[1] * w);
        assert!(x0 as f32 <= (100.0 - reach) * 1.5 && x1 as f32 >= (140.0 + reach) * 1.5);
        assert!(y0 as f32 <= (200.0 - reach) * 1.5 && y1 as f32 >= (210.0 + reach) * 1.5);
        assert_eq!(d.packed_origin(), d.origin[0] | d.origin[1] << 16);

        // 端では格子に丸め、外なら回さない
        let edge = LineDispatch::covering(&spec, &params, &[Splat::new([0.0, 0.0], [0.0; 2], 1.0)])
            .unwrap();
        assert_eq!(edge.origin, [0, 0]);
        let outside = Splat::new([-50.0, 10.0], [0.0; 2], 1.0);
        assert_eq!(LineDispatch::covering(&spec, &params, &[outside]), None);
        assert_eq!(LineDispatch::covering(&spec, &params, &[]), None);
        let full = LineDispatch::full(&spec);
        assert_eq!(full.groups, [144, 204]);
    }

    /// 読み戻しの整列・タイル格子・縦横比・上限を満たさない仕様は拒む
    #[test]
    fn canvas_spec_rejects_invalid() {
        let ok = CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        };
        assert_eq!(ok.validate(), Ok(()));
        assert_eq!(ok.render_scale(), 1.5);
        let bad = [
            CanvasSpec::same_grid(0, 512),
            CanvasSpec::same_grid(520, 512),
            CanvasSpec::same_grid(512, 520),
            CanvasSpec::same_grid(8256, 512),
            // レンダ幅が 64 の倍数でない
            CanvasSpec {
                render_width: 1184,
                render_height: 1184 * 1088 / 768,
                ..ok
            },
            // 縦横比が違う
            CanvasSpec {
                render_height: 1600,
                ..ok
            },
            // レンダ格子がシミュ格子より小さい
            CanvasSpec {
                render_width: 384,
                render_height: 544,
                ..ok
            },
        ];
        for spec in bad {
            assert!(spec.validate().is_err(), "{spec:?} を受け付けました");
        }
    }
}
