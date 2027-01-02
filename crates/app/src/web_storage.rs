//! 描きかけの絵を置く、ブラウザの中のファイル(OPFS)

use crate::web_files::{blob_of, read_blob};
use eframe::wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use gpu::wgpu;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
use studio::WorkCopy;
use wasm_bindgen_futures::JsFuture;

/// 同じ origin にほかのページも置けるので、名前で分ける
const FILE: &str = "kasaneiro-draft.kasane";
const LOCK: &str = "kasaneiro-draft";
const CARD: &str = "kasaneiro-draft";
const OPENING: &str = "kasaneiro-draft-opening";

/// 一度に読み戻して書く量。大きいと、その間の描き直しが遅れる
const CHUNK: u64 = 4 << 20;

/// 更新した直後は、閉じた側のページがまだ鍵を持っていることがある
const LOCK_TRIES: u32 = 12;
const LOCK_RETRY_MS: i32 = 250;

#[wasm_bindgen(wasm_bindgen = eframe::wasm_bindgen)]
extern "C" {
    type LockManager;
    #[wasm_bindgen(method, catch)]
    fn request(
        this: &LockManager,
        name: &str,
        options: &Object,
        granted: &Function,
    ) -> Result<Promise, JsValue>;

    type CompressionStream;
    #[wasm_bindgen(constructor, catch)]
    fn new(format: &str) -> Result<CompressionStream, JsValue>;
}

/// 絵のファイルとは別に、開き直すときに要ること
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct DraftCard {
    pub work_file: Option<String>,
    pub unsaved: bool,
}

/// 書き終えたら置く。書いている途中で絵が消されたら None になる
pub(crate) type PendingCard = Rc<RefCell<Option<DraftCard>>>;

pub(crate) struct Found {
    pub place: DraftPlace,
    pub draft: Option<web_sys::File>,
}

pub(crate) enum Unusable {
    OpenInAnotherTab,
    Refused(String),
}

#[derive(Clone)]
pub(crate) struct DraftPlace(web_sys::FileSystemDirectoryHandle);

pub(crate) async fn find() -> Result<Found, Unusable> {
    forget_opening_when_left();
    let refused = |e: JsValue| Unusable::Refused(format!("{e:?}"));
    if !lock_or_wait().await.map_err(refused)? {
        return Err(Unusable::OpenInAnotherTab);
    }
    let directory = JsFuture::from(storage().map_err(refused)?.get_directory())
        .await
        .map_err(refused)?;
    let place = DraftPlace(directory.unchecked_into());
    let draft = match JsFuture::from(place.0.get_file_handle(FILE)).await {
        Ok(handle) => {
            let handle: web_sys::FileSystemFileHandle = handle.unchecked_into();
            let file = JsFuture::from(handle.get_file()).await.map_err(refused)?;
            let file: web_sys::File = file.unchecked_into();
            // 初めての保存の途中で閉じると、空のファイルだけが残る
            (file.size() > 0.0).then_some(file)
        }
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(refused(e)),
    };
    // 消した絵の片付けが、ページを閉じるまでに終わらなかった
    if draft.is_some() && card().is_none() {
        place.clone().remove().await.map_err(Unusable::Refused)?;
        return Ok(Found { place, draft: None });
    }
    Ok(Found { place, draft })
}

impl DraftPlace {
    /// 書き終えるまで前の絵が残り、途中で閉じられても壊れない
    pub(crate) async fn write(self, copy: WorkCopy, card: PendingCard) -> Result<(), String> {
        let WorkCopy {
            head,
            blobs,
            journal,
        } = copy;
        let blobs = GpuCopies(blobs);
        let journal = match journal {
            Some(journal) => Some(deflate(&journal).await.map_err(|e| describe(&e))?),
            None => None,
        };
        let head = head.encode(journal.as_ref().map(Uint8Array::length))?;
        self.replace_file(&head, blobs, journal.as_ref())
            .await
            .map_err(|e| describe(&e))?;
        if let Some(card) = &*card.borrow() {
            keep_card(card);
        }
        Ok(())
    }

    async fn replace_file(
        &self,
        head: &[u8],
        blobs: GpuCopies,
        journal: Option<&Uint8Array>,
    ) -> Result<(), JsValue> {
        let options = web_sys::FileSystemGetFileOptions::new();
        options.set_create(true);
        let handle = JsFuture::from(self.0.get_file_handle_with_options(FILE, &options)).await?;
        let handle: web_sys::FileSystemFileHandle = handle.unchecked_into();
        let file: web_sys::FileSystemWritableFileStream = JsFuture::from(handle.create_writable())
            .await?
            .unchecked_into();
        let written = async {
            write(&file, &Uint8Array::from(head)).await?;
            blobs.write_to(&file).await?;
            if let Some(journal) = journal {
                write(&file, journal).await?;
            }
            Ok(())
        };
        if let Err(e) = written.await {
            let _ = JsFuture::from(file.abort()).await;
            return Err(e);
        }
        JsFuture::from(file.close()).await?;
        Ok(())
    }

    pub(crate) async fn remove(self) -> Result<(), String> {
        match JsFuture::from(self.0.remove_entry(FILE)).await {
            Err(e) if !is_not_found(&e) => Err(describe(&e)),
            _ => Ok(()),
        }
    }
}

struct GpuCopies(Vec<wgpu::Buffer>);

impl GpuCopies {
    async fn write_to(&self, file: &web_sys::FileSystemWritableFileStream) -> Result<(), JsValue> {
        for buffer in &self.0 {
            let mut start = 0;
            while start < buffer.size() {
                let end = (start + CHUNK).min(buffer.size());
                let part = buffer.slice(start..end);
                mapped(&part).await?;
                // wasm のメモリへ写さずに渡す
                let view = part.get_mapped_range();
                let written = write(file, view.as_uint8array()).await;
                drop(view);
                buffer.unmap();
                written?;
                start = end;
            }
            buffer.destroy();
        }
        Ok(())
    }
}

impl Drop for GpuCopies {
    fn drop(&mut self) {
        for buffer in &self.0 {
            buffer.destroy();
        }
    }
}

async fn mapped(part: &wgpu::BufferSlice<'_>) -> Result<(), JsValue> {
    let arrival = Promise::new(&mut |resolve, reject| {
        part.map_async(wgpu::MapMode::Read, move |result| {
            let _ = match result {
                Ok(()) => resolve.call0(&JsValue::NULL),
                Err(e) => reject.call1(&JsValue::NULL, &format!("{e:?}").into()),
            };
        });
    });
    JsFuture::from(arrival).await.map(|_| ())
}

async fn write(
    file: &web_sys::FileSystemWritableFileStream,
    bytes: &Uint8Array,
) -> Result<(), JsValue> {
    JsFuture::from(file.write_with_js_u8_array(bytes)?).await?;
    Ok(())
}

/// 長く描いた絵の記録は大きくなるので、画面のスレッドの外で圧縮する
async fn deflate(raw: &[u8]) -> Result<Uint8Array, JsValue> {
    let blob = blob_of(&Array::of1(&Uint8Array::from(raw)), "")?;
    let packer = CompressionStream::new("deflate-raw")?;
    let packed = blob.stream().pipe_through(packer.unchecked_ref());
    let packed = web_sys::Response::new_with_opt_readable_stream(Some(&packed))?;
    let packed = JsFuture::from(packed.array_buffer()?).await?;
    Ok(Uint8Array::new(&packed))
}

pub(crate) async fn read(file: web_sys::File) -> Result<Vec<u8>, String> {
    read_blob(&file).await.map_err(|e| describe(&e))
}

/// 通れば、ブラウザが空きを作るために消すことがなくなる
pub(crate) async fn ask_to_persist() {
    let Ok(asked) = storage().and_then(|s| s.persist()) else {
        return;
    };
    match JsFuture::from(asked).await {
        Ok(kept) => log::info!("サイトのデータの保護: {}", kept.is_truthy()),
        Err(e) => log::warn!("サイトのデータを保護できません: {e:?}"),
    }
}

fn storage() -> Result<web_sys::StorageManager, JsValue> {
    let window = web_sys::window().ok_or("window がありません")?;
    Ok(window.navigator().storage())
}

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// 無ければ、絵のファイルが残っていても消した絵と見なす
pub(crate) fn keep_card(card: &DraftCard) {
    if let Some(storage) = local_storage()
        && let Ok(json) = serde_json::to_string(card)
    {
        let _ = storage.set_item(CARD, &json);
    }
}

pub(crate) fn remove_card() {
    if let Some(storage) = local_storage() {
        let _ = storage.remove_item(CARD);
    }
}

pub(crate) fn card() -> Option<DraftCard> {
    let json = local_storage()?.get_item(CARD).ok()??;
    Some(serde_json::from_str(&json).unwrap_or(DraftCard {
        work_file: None,
        unsaved: true,
    }))
}

/// 開いている途中で更新しただけのときは、落ちたことにしない
fn forget_opening_when_left() {
    let forget = Closure::<dyn Fn()>::new(|| mark_opening(false));
    if let Some(window) = web_sys::window() {
        let _ =
            window.add_event_listener_with_callback("pagehide", forget.as_ref().unchecked_ref());
    }
    forget.forget();
}

/// 開く途中でページが落ちると残るので、次に開いたときに、また落ちるのを避けられる
pub(crate) fn mark_opening(opening: bool) {
    if let Some(storage) = local_storage() {
        let _ = if opening {
            storage.set_item(OPENING, "1")
        } else {
            storage.remove_item(OPENING)
        };
    }
}

pub(crate) fn died_while_opening() -> bool {
    local_storage().is_some_and(|s| s.get_item(OPENING).is_ok_and(|mark| mark.is_some()))
}

/// 2つのタブが同じファイルへ書くと、片方の絵が消える
async fn lock_or_wait() -> Result<bool, JsValue> {
    for _ in 0..LOCK_TRIES {
        if lock().await? {
            return Ok(true);
        }
        wait(LOCK_RETRY_MS).await?;
    }
    Ok(false)
}

/// 取れた鍵は、ページを閉じるまで持ち続ける
async fn lock() -> Result<bool, JsValue> {
    let navigator = web_sys::window().ok_or("window がありません")?.navigator();
    let locks: LockManager = Reflect::get(&navigator, &"locks".into())?.unchecked_into();
    let options = Object::new();
    Reflect::set(&options, &"ifAvailable".into(), &true.into())?;
    let mut asked = Err(JsValue::UNDEFINED);
    let answer = Promise::new(&mut |resolve, _| {
        let granted = Closure::once_into_js(move |lock: JsValue| -> JsValue {
            let held = !lock.is_null();
            let _ = resolve.call1(&JsValue::NULL, &held.into());
            if held {
                Promise::new(&mut |_, _| {}).into()
            } else {
                JsValue::NULL
            }
        });
        asked = locks.request(LOCK, &options, granted.unchecked_ref());
    });
    // サイトのデータを禁じたブラウザでは、鍵の答えが来ずに、頼んだほうが失敗する
    let answer = Promise::race(&Array::of2(&answer, &asked?.into()));
    Ok(JsFuture::from(answer).await?.is_truthy())
}

async fn wait(ms: i32) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("window がありません")?;
    let passed = Promise::new(&mut |resolve, _| {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    JsFuture::from(passed).await.map(|_| ())
}

fn is_not_found(e: &JsValue) -> bool {
    Reflect::get(e, &"name".into()).is_ok_and(|name| name == "NotFoundError")
}

fn describe(e: &JsValue) -> String {
    let name = Reflect::get(e, &"name".into()).ok();
    if name.is_some_and(|name| name == "QuotaExceededError") {
        return "端末の空きが足りません".to_owned();
    }
    format!("{e:?}")
}
