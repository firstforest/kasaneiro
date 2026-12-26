//! ユーザーが付けた名前・入力した文字・線の座標は残さない([`op_name`])。
//! 時刻はどれも起動からのミリ秒で、その出来事が始まった時

mod name;
mod recorder;
mod report;

pub use name::{BUTTONS, op_name};
pub use recorder::Recorder;
pub use report::{Session, report};

use serde::{Deserialize, Serialize};

/// 行の形を変えたら上げる
pub const VERSION: u32 = 1;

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
    Pointer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    DriedLayer,
    NothingToPick,
    EmptyWet,
    NothingToUndo,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Undone {
    Wet,
    Line,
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
    Stroke {
        tool: String,
        pen: bool,
        ms: u64,
    },
    /// `ms` は押し続ける操作とスライダーだけ
    Use {
        op: String,
        by: By,
        #[serde(skip_serializing_if = "Option::is_none")]
        ms: Option<u64>,
    },
    /// `by` は閉じた部品(Esc・背景クリックなら null)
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
    Away {
        ms: u64,
    },
    /// `shot` は画面の画像のファイル名(撮れなければ null)
    Mark {
        shot: Option<String>,
    },
    End,
}
