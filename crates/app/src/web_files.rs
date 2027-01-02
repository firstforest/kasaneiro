use crate::{FileModal, PaintApp};
use canvas::CanvasSpec;
use eframe::wasm_bindgen::{JsCast, JsValue, closure::Closure};
use gpu::Readback;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use work::WorkFile;

/// ブラウザがダウンロードを読み終えるまで Blob を残しておく
const REVOKE_AFTER_MS: i32 = 60_000;

const READING: &str = "読込中: ";

enum Picking {
    Reading { file_name: String },
    Read { file_name: String, bytes: Vec<u8> },
    Failed(String),
}

type Picked = Rc<RefCell<Option<Picking>>>;

#[derive(Default)]
pub(crate) struct WebFiles {
    work: Option<(String, Readback<WorkFile>)>,
    image: Option<(String, CanvasSpec, Readback<Vec<u8>>)>,
    picked: Picked,
    opened: Option<WorkFile>,
}

impl WebFiles {
    pub(crate) fn is_saving(&self) -> bool {
        self.work.is_some()
    }

    pub(crate) fn exporting_image(&self) -> bool {
        self.image.is_some()
    }

    fn start_image(&mut self, file_name: String, canvas: CanvasSpec, image: Readback<Vec<u8>>) {
        self.image = Some((file_name, canvas, image));
    }

    /// ブラウザは、ユーザーがボタンを押した直後にしかファイル選択を開かせない
    fn pick_work(&mut self) -> Result<(), String> {
        // 前に開いた選択が遅れて届いても混ざらないように、受け取り口ごと替える
        self.picked = Picked::default();
        open_picker(self.picked.clone()).map_err(|e| format!("ファイルを選べません: {e:?}"))
    }

    pub(crate) fn forget_opened(&mut self) {
        self.opened = None;
    }
}

impl PaintApp {
    pub(crate) fn ask_open_work(&mut self) {
        if let Err(e) = self.web_files.pick_work() {
            self.show_file_error(e);
        }
    }

    pub(crate) fn ask_save_work(&mut self) {
        self.work_name.name = self.studio.document().work_name().unwrap_or_default();
        self.work_name.error = None;
        self.file_modal = Some(FileModal::WorkName);
    }

    /// 届くまでに描き足した分は入らないので、保存した扱いは要求した時点で付ける
    pub(crate) fn save_work(&mut self, path: &Path) {
        if self.web_files.work.is_some() {
            self.show_file_error("前の保存がまだ終わっていません".to_owned());
            return;
        }
        let work = self.studio.begin_export_work();
        self.studio.document_mut().saved_as(path);
        self.name_draft();
        let name = self.picture_name();
        self.status_msg = Some(format!("保存中: {name}"));
        self.web_files.work = Some((name, work));
    }

    pub(crate) fn ask_save_image(&mut self) {
        let file_name = self.snapshot_name();
        let result = self.begin_download_image(file_name);
        self.show_image_result(result);
    }

    fn show_image_result(&mut self, result: Result<String, String>) {
        match result {
            Ok(status) => self.status_msg = Some(status),
            Err(e) => {
                self.status_msg = None;
                self.show_file_error(format!("PNG の書き出しに失敗: {e}"));
            }
        }
    }

    fn begin_download_image(&mut self, file_name: String) -> Result<String, String> {
        if self.web_files.exporting_image() {
            return Err("前の書き出しがまだ終わっていません".to_owned());
        }
        let image = self.studio.begin_export_image()?;
        let status = format!("書き出し中: {file_name}");
        self.web_files
            .start_image(file_name, self.studio.canvas_spec(), image);
        Ok(status)
    }

    pub(crate) fn open_work(&mut self, path: &Path) {
        if let Some(file) = self.web_files.opened.take() {
            self.show_work(path, file);
        }
    }

    pub(crate) fn poll_files(&mut self, _window: &eframe::Frame) {
        if let Some((name, work)) = &mut self.web_files.work
            && let Some(result) = work.poll()
        {
            let file_name = format!("{name}.{}", work::EXT);
            self.web_files.work = None;
            let result = result
                .and_then(|w| work::encode(&w))
                .and_then(|bytes| download(&file_name, "application/octet-stream", &bytes));
            match result {
                Ok(()) => self.status_msg = Some(format!("保存: {file_name}")),
                Err(e) => {
                    self.studio.document_mut().save_failed();
                    // 保存できていない絵を、選んであったファイルで置き換えない
                    self.web_files.picked = Picked::default();
                    self.status_msg = None;
                    self.show_file_error(format!("保存に失敗: {e}"));
                }
            }
        }
        if let Some((file_name, canvas, image)) = &mut self.web_files.image
            && let Some(result) = image.poll()
        {
            let result = result
                .and_then(|rgba| {
                    let mut png = Vec::new();
                    store::export::write_png(
                        &mut png,
                        canvas.render_width,
                        canvas.render_height,
                        &rgba,
                        canvas::print_pixels_per_meter(canvas),
                    )?;
                    download(file_name, "image/png", &png)
                })
                .map(|()| format!("保存: {file_name}"));
            self.web_files.image = None;
            self.show_image_result(result);
        }
        // 保存できたか分かるまで、いまの絵を置き換えない
        if self.web_files.work.is_some() || self.modal_open() || self.studio.is_painting() {
            return;
        }
        let picked = self.web_files.picked.borrow_mut().take();
        let read = match picked {
            None => return,
            Some(Picking::Reading { file_name }) => {
                self.status_msg = Some(format!("{READING}{file_name}"));
                return;
            }
            Some(Picking::Read { file_name, bytes }) => {
                store::works::parse(&file_name, &bytes).map(|work| (PathBuf::from(file_name), work))
            }
            Some(Picking::Failed(e)) => Err(e),
        };
        if self
            .status_msg
            .as_ref()
            .is_some_and(|s| s.starts_with(READING))
        {
            self.status_msg = None;
        }
        match read {
            Ok((path, work)) => {
                self.web_files.opened = Some(work);
                if self.studio.has_picture() {
                    self.opening = Some(path);
                    self.file_modal = Some(FileModal::WorkLoad);
                } else {
                    self.open_work(&path);
                }
            }
            Err(e) => self.show_file_error(e),
        }
    }
}

fn document() -> Result<web_sys::Document, JsValue> {
    web_sys::window()
        .and_then(|w| w.document())
        .ok_or_else(|| "document がありません".into())
}

fn download(file_name: &str, mime: &str, bytes: &[u8]) -> Result<(), String> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = blob_of(&parts, mime).map_err(|e| format!("{file_name} を渡せません: {e:?}"))?;
    download_blob(file_name, &blob)
}

pub(crate) fn blob_of(parts: &js_sys::Array, mime: &str) -> Result<web_sys::Blob, JsValue> {
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    web_sys::Blob::new_with_u8_array_sequence_and_options(parts, &options)
}

pub(crate) fn download_blob(file_name: &str, blob: &web_sys::Blob) -> Result<(), String> {
    try_download(file_name, blob).map_err(|e| format!("{file_name} を渡せません: {e:?}"))
}

fn try_download(file_name: &str, blob: &web_sys::Blob) -> Result<(), JsValue> {
    let url = web_sys::Url::create_object_url_with_blob(blob)?;
    let link: web_sys::HtmlAnchorElement = document()?.create_element("a")?.dyn_into()?;
    link.set_href(&url);
    link.set_download(file_name);
    link.click();
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    web_sys::window()
        .ok_or("window がありません")?
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            revoke.unchecked_ref(),
            REVOKE_AFTER_MS,
        )?;
    Ok(())
}

pub(crate) fn on_iphone_or_ipad() -> bool {
    let Some(navigator) = web_sys::window().map(|w| w.navigator()) else {
        return false;
    };
    let user_agent = navigator.user_agent().unwrap_or_default();
    let is_iphone_or_ipad = user_agent.contains("iPhone") || user_agent.contains("iPad");
    let is_ipad_requesting_desktop_site =
        user_agent.contains("Macintosh") && navigator.max_touch_points() > 1;
    is_iphone_or_ipad || is_ipad_requesting_desktop_site
}

fn open_picker(picked: Picked) -> Result<(), JsValue> {
    let input: web_sys::HtmlInputElement = document()?.create_element("input")?.dyn_into()?;
    input.set_type("file");
    let picker_grays_out_unregistered_extensions = on_iphone_or_ipad();
    if !picker_grays_out_unregistered_extensions {
        input.set_accept(&format!(".{}", work::EXT));
    }
    let source = input.clone();
    let on_change = Closure::<dyn FnMut()>::new(move || {
        let Some(file) = source.files().and_then(|files| files.get(0)) else {
            return;
        };
        let picked = picked.clone();
        let file_name = file.name();
        *picked.borrow_mut() = Some(Picking::Reading {
            file_name: file_name.clone(),
        });
        spawn_local(async move {
            let result = match read_work(&file, &file_name).await {
                Ok(bytes) => Picking::Read { file_name, bytes },
                Err(e) => Picking::Failed(e),
            };
            *picked.borrow_mut() = Some(result);
        });
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    // 選択を閉じるまで input が片付けられないように、受け手ごと残す
    on_change.forget();
    input.click();
    Ok(())
}

/// 大きいファイルを選ばれてもメモリを使い切らないように、先頭で作品と分かってから全体を読む
async fn read_work(file: &web_sys::File, file_name: &str) -> Result<Vec<u8>, String> {
    let unreadable = |e: JsValue| format!("{file_name} を読めません: {e:?}");
    let head = file
        .slice_with_i32_and_i32(0, work::MAGIC_LEN as i32)
        .map_err(unreadable)?;
    let head = read_blob(&head).await.map_err(unreadable)?;
    store::works::check_head(file_name, &head)?;
    read_blob(file).await.map_err(unreadable)
}

pub(crate) async fn read_blob(blob: &web_sys::Blob) -> Result<Vec<u8>, JsValue> {
    let source = js_sys::Uint8Array::new(&JsFuture::from(blob.array_buffer()).await?);
    let len = source.length() as usize;
    let mut bytes = Vec::new();
    // `to_vec` は確保に失敗するとアプリごと落ちる
    bytes
        .try_reserve_exact(len)
        .map_err(|_| "メモリが足りません")?;
    bytes.resize(len, 0);
    source.copy_to(&mut bytes);
    Ok(bytes)
}
