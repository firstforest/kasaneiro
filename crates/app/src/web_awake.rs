//! 動画を書き出している間、画面が自動で消えてブラウザが止まらないようにする

use eframe::wasm_bindgen::{JsCast, JsValue};
use js_sys::{Function, Promise, Reflect};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen_futures::{JsFuture, spawn_local};

#[derive(Default)]
enum Lock {
    #[default]
    Released,
    Asking,
    Held(JsValue),
    Refused,
}

/// 捨てると、画面がふだんどおり消えるように戻る
#[derive(Default)]
pub(crate) struct ScreenAwake(Rc<RefCell<Lock>>);

impl ScreenAwake {
    /// ほかのタブを見ると外れるので、フレームごとに呼ぶ
    pub(crate) fn keep(&self) {
        let lost = match &*self.0.borrow() {
            Lock::Released => true,
            Lock::Held(lock) => {
                Reflect::get(lock, &"released".into()).is_ok_and(|released| released.is_truthy())
            }
            Lock::Asking | Lock::Refused => false,
        };
        if !lost {
            return;
        }
        let Ok(asked) = ask() else {
            *self.0.borrow_mut() = Lock::Refused;
            return;
        };
        *self.0.borrow_mut() = Lock::Asking;
        let lock = Rc::downgrade(&self.0);
        spawn_local(async move {
            let answer = JsFuture::from(asked).await;
            match (lock.upgrade(), answer) {
                (Some(lock), Ok(held)) => *lock.borrow_mut() = Lock::Held(held),
                (Some(lock), Err(_)) => *lock.borrow_mut() = Lock::Refused,
                (None, Ok(held)) => release(&held),
                (None, Err(_)) => {}
            }
        });
    }
}

impl Drop for ScreenAwake {
    fn drop(&mut self) {
        if let Lock::Held(lock) = &*self.0.borrow() {
            release(lock);
        }
    }
}

fn ask() -> Result<Promise, JsValue> {
    let navigator = web_sys::window().ok_or("window がありません")?.navigator();
    let wake_lock = Reflect::get(&navigator, &"wakeLock".into())?;
    let request: Function = Reflect::get(&wake_lock, &"request".into())?.dyn_into()?;
    request.call1(&wake_lock, &"screen".into())?.dyn_into()
}

fn release(lock: &JsValue) {
    if let Ok(release) = Reflect::get(lock, &"release".into())
        && let Some(release) = release.dyn_ref::<Function>()
    {
        let _ = release.call0(lock);
    }
}
