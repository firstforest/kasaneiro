//! 使い方のログ: 描いている間の UI 操作のうち、何を残し、どうまとめ、どう数えるか([`report`])。
//!
//! 残すのは事実(いつ・何を・どう押したか)だけで、使いにくさの判定は読む側で行う。
//! ユーザーが付けた名前・入力した文字・線の座標は残さない([`op_name`])。
//! 時刻はどれも起動からのミリ秒で、その出来事が**始まった**時。

mod name;
mod recorder;
mod report;

pub use name::{BUTTONS, op_name};
pub use recorder::Recorder;
pub use report::{Session, report};

use serde::{Deserialize, Serialize};

/// 行の形を変えたら上げる
pub const VERSION: u32 = 1;

/// ログの1行
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub t: u64,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Key,
    /// マウス・ペンで画面の部品を押した
    Pointer,
}

/// 操作を断った理由
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// 乾いた層を選んだまま描こうとした
    DriedLayer,
    /// スポイトの先に濡れた絵の具がない
    NothingToPick,
    /// 水彩が空なのに乾かそうとした
    EmptyWet,
    /// 戻すものがないのに元に戻そうとした
    NothingToUndo,
    /// キャンバスの操作が失敗した(層の枚数の上限など)
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Undone {
    Wet,
    Line,
    /// 確定していない範囲選択の変形
    Selection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "e", rename_all = "snake_case")]
pub enum Event {
    Start {
        v: u32,
        build: String,
        os: String,
        window: [u32; 2],
    },
    Canvas {
        size: [u32; 2],
    },
    /// 筆を下ろしてから離すまで
    Stroke {
        tool: String,
        /// false = マウス
        pen: bool,
        ms: u64,
    },
    /// 部品かキーを使った。`ms` は押し続ける操作とスライダーだけ
    Use {
        op: String,
        by: By,
        #[serde(skip_serializing_if = "Option::is_none")]
        ms: Option<u64>,
    },
    /// モーダルを開いてから閉じるまで。`by` は閉じた部品(Esc・背景クリックなら null)
    Modal {
        id: String,
        ms: u64,
        by: Option<String>,
    },
    Undo {
        kind: Undone,
    },
    Refused {
        why: Refusal,
    },
    Layer {
        layer: String,
    },
    Panels {
        shown: bool,
    },
    /// 窓が裏に回っていた
    Away {
        ms: u64,
    },
    /// 引っかかった所の印。`shot` は画面の画像のファイル名(撮れなければ null)
    Mark {
        shot: Option<String>,
    },
    End,
}
