//! 合図の送受信。同じ PC の中の UDP に、1通 = 1合図の JSON を流す。
//!
//! `{"v":1,"type":"stroke_move","x":0.5,"y":0.2,"pressure":0.6,"speed":0.1}`

use cue::Cue;
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, UdpSocket};
use std::time::Duration;

/// 欄の意味を変えたとき・消したときに上げる
pub const VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 47810;

#[derive(Serialize, Deserialize)]
struct Packet {
    v: u32,
    #[serde(flatten)]
    cue: Cue,
}

pub fn encode(cue: &Cue) -> Vec<u8> {
    serde_json::to_vec(&Packet {
        v: VERSION,
        cue: *cue,
    })
    .expect("合図は JSON にできる")
}

pub fn decode(bytes: &[u8]) -> Result<Cue, String> {
    #[derive(Deserialize)]
    struct Head {
        v: u32,
    }
    let bad = |e: serde_json::Error| format!("合図を読めません: {e}");
    let head: Head = serde_json::from_slice(bytes).map_err(bad)?;
    if head.v != VERSION {
        return Err(format!(
            "合図の版が違います(届いた版 {} / 読める版 {VERSION})。かさねいろとかさねおとを同じ版にしてください",
            head.v
        ));
    }
    serde_json::from_slice::<Packet>(bytes)
        .map(|p| p.cue)
        .map_err(bad)
}

pub struct Sender {
    socket: UdpSocket,
}

impl Sender {
    pub fn new(port: u16) -> Result<Self, String> {
        let open = || {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
            socket.connect((Ipv4Addr::LOCALHOST, port))?;
            socket.set_nonblocking(true)?;
            Ok(socket)
        };
        open()
            .map(|socket| Self { socket })
            .map_err(|e: std::io::Error| format!("合図の送信を始められません: {e}"))
    }

    /// 受け手がいなくても失敗にしない
    pub fn send(&self, cue: &Cue) {
        let bytes = encode(cue);
        // 受け手がいなかった前の1通の失敗が次の send に返ることがあるので、1回だけ送り直す
        if self.socket.send(&bytes).is_err() {
            let _ = self.socket.send(&bytes);
        }
    }
}

pub struct Receiver {
    socket: UdpSocket,
}

impl Receiver {
    pub fn bind(port: u16, timeout: Duration) -> Result<Self, String> {
        let open = || {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, port))?;
            socket.set_read_timeout(Some(timeout))?;
            Ok(socket)
        };
        open()
            .map(|socket| Self { socket })
            .map_err(|e: std::io::Error| {
                format!("ポート {port} で待ち受けられません(かさねおとが既に動いていませんか): {e}")
            })
    }

    pub fn port(&self) -> Option<u16> {
        self.socket.local_addr().ok().map(|a| a.port())
    }

    /// `timeout` まで待って届かなければ None
    pub fn recv(&self) -> Option<Result<Cue, String>> {
        let mut buf = [0u8; 1024];
        let n = self.socket.recv(&mut buf).ok()?;
        Some(decode(&buf[..n]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cue::{BrushTone, CueTool, DryAction, Hsv};

    fn samples() -> Vec<Cue> {
        vec![
            Cue::StrokeBegin {
                tool: CueTool::LineEraser,
                x: 0.25,
                y: 0.5,
                pressure: 0.0,
            },
            Cue::StrokeMove {
                x: 0.0,
                y: 1.0,
                pressure: 0.5,
                speed: 0.125,
            },
            Cue::StrokeEnd {
                secs: 1.5,
                distance: 0.75,
            },
            Cue::Brush(BrushTone::default()),
            Cue::Brush(BrushTone {
                color: Some(Hsv {
                    h: 0.5,
                    s: 0.25,
                    v: 1.0,
                }),
                water: 0.5,
            }),
            Cue::Dry {
                action: DryAction::Bake,
            },
            Cue::Stack {
                count: 2,
                base: true,
            },
            Cue::Layer {
                index: 1,
                color: None,
                strength: 0.5,
            },
        ]
    }

    #[test]
    fn json_roundtrip() {
        for cue in samples() {
            assert_eq!(decode(&encode(&cue)), Ok(cue));
        }
        assert_eq!(
            encode(&samples()[5]),
            br#"{"v":1,"type":"dry","action":"bake"}"#
        );
    }

    #[test]
    fn other_versions_are_refused() {
        let err = decode(br#"{"v":2,"type":"unknown_in_v1"}"#).unwrap_err();
        assert!(err.contains("版が違います"), "{err}");
        assert!(decode(b"not json").is_err());
    }

    #[test]
    fn cues_arrive_over_udp() {
        let receiver = Receiver::bind(0, Duration::from_secs(2)).unwrap();
        let sender = Sender::new(receiver.port().unwrap()).unwrap();
        for cue in samples() {
            sender.send(&cue);
            assert_eq!(receiver.recv(), Some(Ok(cue)));
        }
    }

    #[test]
    fn sending_without_a_receiver_is_harmless() {
        let port = Receiver::bind(0, Duration::from_millis(1))
            .unwrap()
            .port()
            .unwrap();
        let sender = Sender::new(port).unwrap();
        for cue in samples() {
            sender.send(&cue);
        }
    }
}
