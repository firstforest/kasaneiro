//! ブラウザの WebCodecs で H.264 に圧縮し、MP4 にまとめる

use crate::web_files::blob_of;
use eframe::wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use mp4::{Sample, Track};
use std::cell::RefCell;
use std::rc::Rc;
use timelapse::FPS;
use wasm_bindgen_futures::JsFuture;

const MICROS_PER_SEC: f64 = 1_000_000.0;
const KEY_FRAME_EVERY: u32 = 2 * FPS;
/// High・Main・Baseline の Level 5.1(いちばん大きい A4 縦の 1664×2352 まで入る)
const PROFILES: [&str; 3] = ["avc1.640033", "avc1.4d0033", "avc1.42e033"];
const BITS_PER_PIXEL: f64 = 0.25;
const MIN_BITRATE: f64 = 4_000_000.0;
const MAX_BITRATE: f64 = 30_000_000.0;

#[wasm_bindgen(wasm_bindgen = eframe::wasm_bindgen)]
extern "C" {
    type VideoEncoder;
    #[wasm_bindgen(constructor, catch)]
    fn new(init: &Object) -> Result<VideoEncoder, JsValue>;
    #[wasm_bindgen(static_method_of = VideoEncoder, js_name = isConfigSupported, catch)]
    fn is_config_supported(config: &Object) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn configure(this: &VideoEncoder, config: &Object) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn encode(this: &VideoEncoder, frame: &VideoFrame, options: &Object) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn flush(this: &VideoEncoder) -> Result<Promise, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn close(this: &VideoEncoder) -> Result<(), JsValue>;
    #[wasm_bindgen(method, getter, js_name = encodeQueueSize)]
    fn encode_queue_size(this: &VideoEncoder) -> u32;

    type VideoFrame;
    #[wasm_bindgen(constructor, catch)]
    fn new(source: &JsValue, init: &Object) -> Result<VideoFrame, JsValue>;
    #[wasm_bindgen(method)]
    fn close(this: &VideoFrame);

    type EncodedVideoChunk;
    #[wasm_bindgen(method, getter, js_name = type)]
    fn kind(this: &EncodedVideoChunk) -> String;
    #[wasm_bindgen(method, getter)]
    fn timestamp(this: &EncodedVideoChunk) -> f64;
    #[wasm_bindgen(method, getter, js_name = byteLength)]
    fn byte_length(this: &EncodedVideoChunk) -> u32;
    #[wasm_bindgen(method, catch, js_name = copyTo)]
    fn copy_to(this: &EncodedVideoChunk, destination: &Uint8Array) -> Result<(), JsValue>;
}

/// 圧縮したコマは、使い終えても縮まない wasm のメモリではなく、ブラウザの側に置く
#[derive(Default)]
struct Reel {
    chunks: Array,
    samples: Vec<Sample>,
    decoder_config: Option<Vec<u8>>,
    flushed: bool,
    error: Option<String>,
}

pub(crate) struct Movie {
    encoder: VideoEncoder,
    reel: Rc<RefCell<Reel>>,
    width: u32,
    height: u32,
    frames: u32,
    _on_chunk: Closure<dyn FnMut(EncodedVideoChunk, JsValue)>,
    _on_error: Closure<dyn FnMut(JsValue)>,
}

pub(crate) async fn supported_config(width: u32, height: u32) -> Result<Object, String> {
    if !Reflect::has(&js_sys::global(), &"VideoEncoder".into()).unwrap_or(false) {
        return Err("このブラウザは動画の書き出しに対応していません".to_owned());
    }
    for profile in PROFILES {
        let config = encoder_config(profile, width, height);
        let Ok(asked) = VideoEncoder::is_config_supported(&config) else {
            continue;
        };
        let supported = JsFuture::from(asked)
            .await
            .and_then(|answer| Reflect::get(&answer, &"supported".into()))
            .is_ok_and(|supported| supported.is_truthy());
        if supported {
            return Ok(config);
        }
    }
    Err(format!(
        "このブラウザでは {width}×{height} の動画を書き出せません"
    ))
}

fn encoder_config(codec: &str, width: u32, height: u32) -> Object {
    let bitrate = f64::from(width) * f64::from(height) * f64::from(FPS) * BITS_PER_PIXEL;
    object(&[
        ("codec", codec.into()),
        ("width", width.into()),
        ("height", height.into()),
        ("framerate", FPS.into()),
        ("bitrate", bitrate.clamp(MIN_BITRATE, MAX_BITRATE).into()),
        ("latencyMode", "quality".into()),
        ("avc", object(&[("format", "avc".into())]).into()),
    ])
}

impl Movie {
    pub(crate) fn start(config: &Object, width: u32, height: u32) -> Result<Self, String> {
        let reel = Rc::new(RefCell::new(Reel::default()));
        let on_chunk = Closure::new({
            let reel = reel.clone();
            move |chunk: EncodedVideoChunk, metadata: JsValue| {
                let mut reel = reel.borrow_mut();
                if let Err(e) = reel.add(&chunk, &metadata) {
                    reel.error = Some(describe(&e));
                }
            }
        });
        let on_error = Closure::new({
            let reel = reel.clone();
            move |e: JsValue| reel.borrow_mut().error = Some(describe(&e))
        });
        let encoder = VideoEncoder::new(&object(&[
            ("output", function(&on_chunk)),
            ("error", function(&on_error)),
        ]))
        .map_err(|e| describe(&e))?;
        encoder.configure(config).map_err(|e| describe(&e))?;
        Ok(Self {
            encoder,
            reel,
            width,
            height,
            frames: 0,
            _on_chunk: on_chunk,
            _on_error: on_error,
        })
    }

    pub(crate) fn waiting_frames(&self) -> u32 {
        self.encoder.encode_queue_size()
    }

    pub(crate) fn error(&self) -> Option<String> {
        self.reel.borrow().error.clone()
    }

    pub(crate) fn add_image(&mut self, rgba: &[u8], frames: u32) -> Result<(), String> {
        self.try_add_image(rgba, frames).map_err(|e| describe(&e))
    }

    fn try_add_image(&mut self, rgba: &[u8], frames: u32) -> Result<(), JsValue> {
        let image = VideoFrame::new(
            &Uint8Array::from(rgba),
            &object(&[
                ("format", "RGBX".into()),
                ("codedWidth", self.width.into()),
                ("codedHeight", self.height.into()),
                ("timestamp", 0.into()),
            ]),
        )?;
        let added = (0..frames).try_for_each(|_| self.add_frame(&image));
        image.close();
        added
    }

    fn add_frame(&mut self, image: &VideoFrame) -> Result<(), JsValue> {
        let micros = |frame: u32| (f64::from(frame) * MICROS_PER_SEC / f64::from(FPS)).round();
        let start = micros(self.frames);
        let frame = VideoFrame::new(
            image,
            &object(&[
                ("timestamp", start.into()),
                ("duration", (micros(self.frames + 1) - start).into()),
            ]),
        )?;
        let key = self.frames.is_multiple_of(KEY_FRAME_EVERY);
        let encoded = self
            .encoder
            .encode(&frame, &object(&[("keyFrame", key.into())]));
        frame.close();
        self.frames += 1;
        encoded
    }

    pub(crate) fn end(&self) -> Result<(), String> {
        let flushed = JsFuture::from(self.encoder.flush().map_err(|e| describe(&e))?);
        let reel = self.reel.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let result = flushed.await;
            let mut reel = reel.borrow_mut();
            match result {
                Ok(_) => reel.flushed = true,
                Err(e) => reel.error = Some(describe(&e)),
            }
        });
        Ok(())
    }

    /// 圧縮が終わるまで None
    pub(crate) fn finished(&self) -> Option<Result<web_sys::Blob, String>> {
        let reel = self.reel.borrow();
        if let Some(e) = &reel.error {
            return Some(Err(e.clone()));
        }
        reel.flushed.then(|| self.file(&reel))
    }

    fn file(&self, reel: &Reel) -> Result<web_sys::Blob, String> {
        let header = mp4::header(
            &Track {
                width: self.width as u16,
                height: self.height as u16,
                fps: FPS,
                decoder_config: reel
                    .decoder_config
                    .as_deref()
                    .ok_or("ブラウザが動画の形式を返しません")?,
            },
            &reel.samples,
        )?;
        let parts = Array::of1(&Uint8Array::from(&header[..])).concat(&reel.chunks);
        blob_of(&parts, "video/mp4").map_err(|e| describe(&e))
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        // エラーで既に閉じているときは失敗してよい
        let _ = self.encoder.close();
    }
}

impl Reel {
    fn add(&mut self, chunk: &EncodedVideoChunk, metadata: &JsValue) -> Result<(), JsValue> {
        let config = match metadata.is_object() {
            true => Reflect::get(metadata, &"decoderConfig".into())?,
            false => JsValue::UNDEFINED,
        };
        if config.is_object() {
            let description = Reflect::get(&config, &"description".into())?;
            if description.is_object() {
                self.decoder_config = Some(Uint8Array::new(&description).to_vec());
            }
        }
        let bytes = Uint8Array::new_with_length(chunk.byte_length());
        chunk.copy_to(&bytes)?;
        self.chunks.push(&bytes);
        self.samples.push(Sample {
            bytes: chunk.byte_length(),
            key: chunk.kind() == "key",
            shown_at: (chunk.timestamp() * f64::from(FPS) / MICROS_PER_SEC).round() as u32,
        });
        Ok(())
    }
}

fn function<T: ?Sized>(closure: &Closure<T>) -> JsValue {
    closure.as_ref().unchecked_ref::<Function>().into()
}

fn object(fields: &[(&str, JsValue)]) -> Object {
    let object = Object::new();
    for (name, value) in fields {
        Reflect::set(&object, &(*name).into(), value).expect("作ったばかりの値には書ける");
    }
    object
}

fn describe(e: &JsValue) -> String {
    format!("{e:?}")
}
