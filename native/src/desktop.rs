use super::*;
use std::sync::{atomic::AtomicUsize, mpsc, Mutex};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

enum Message {
    Action(Value),
    RecordError,
}
struct Bridge {
    tx: mpsc::Sender<Message>,
    cancel: Arc<AtomicBool>,
    pending: AtomicUsize,
    recording: AtomicBool,
}
impl Bridge {
    fn busy(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0 || self.recording.load(Ordering::Acquire)
    }
}
#[tauri::command]
fn dispatch(
    app: tauri::AppHandle,
    message: Value,
    state: tauri::State<'_, Arc<Bridge>>,
) -> Result<(), ()> {
    if s(&message, "action") == "cancel" {
        state.cancel.store(true, Ordering::Release);
        return Ok(());
    }
    let queued = state.pending.fetch_add(1, Ordering::AcqRel);
    if history::handles(s(&message, "action"))
        && (queued > 0 || state.recording.load(Ordering::Acquire))
    {
        state.pending.fetch_sub(1, Ordering::AcqRel);
        let _ = app.emit(
            "dueting",
            json!({"type":"warning","message":"녹음이나 진행 중인 작업을 마친 뒤 다시 시도하세요."}),
        );
        return Ok(());
    }
    if state.tx.send(Message::Action(message)).is_err() {
        state.pending.fetch_sub(1, Ordering::AcqRel);
        return Err(());
    }
    Ok(())
}

type Updates = Mutex<Option<update::Release>>;
const UPDATE_BUSY: &str = "업데이트 작업을 마치고 다시 시도하세요.";

#[tauri::command]
async fn check_update(app: tauri::AppHandle) -> Res<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let updates = app.state::<Updates>();
        let mut slot = updates.try_lock().map_err(|_| UPDATE_BUSY)?;
        *slot = None;
        *slot = update::check()?;
        Ok(slot.as_ref().map(|r| r.tag.clone()))
    })
    .await
    .map_err(|_| UPDATE_BUSY)?
}

#[tauri::command]
async fn download_update(app: tauri::AppHandle, tag: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let updates = app.state::<Updates>();
        let slot = updates.try_lock().map_err(|_| UPDATE_BUSY)?;
        let release = slot
            .as_ref()
            .filter(|r| r.tag == tag)
            .ok_or("업데이트를 다시 확인하세요.")?;
        let cache = app
            .path()
            .app_cache_dir()
            .map_err(|_| "캐시 폴더를 열 수 없습니다.")?;
        let dmg = release.download(&cache.join("Updates"))?;
        platform::open(dmg.to_str().ok_or("설치 파일 경로를 읽을 수 없습니다.")?)
    })
    .await
    .map_err(|_| UPDATE_BUSY)?
}

#[tauri::command]
fn open_releases(updates: tauri::State<'_, Updates>) -> Res<()> {
    let page = updates
        .try_lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(update::Release::page))
        .unwrap_or(update::releases_page()?);
    platform::open(&page)
}

pub fn run() {
    let smoke = std::env::args().nth(1).as_deref() == Some("--ui-test");
    let (tx, rx) = mpsc::channel();
    let bridge = Arc::new(Bridge {
        tx: tx.clone(),
        cancel: Arc::new(false.into()),
        pending: 0.into(),
        recording: false.into(),
    });
    let worker = bridge.clone();
    let app = tauri::Builder::default()
        .manage(bridge.clone())
        .manage(Updates::default())
        .invoke_handler(tauri::generate_handler![
            dispatch,
            check_update,
            download_update,
            open_releases
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let events = handle.clone();
            let emit: Emit = Arc::new(move |v| {
                let failed = v["type"] == "recordError";
                let _ = events.emit("dueting", v);
                if failed {
                    let _ = tx.send(Message::RecordError);
                }
            });
            let tmp = if smoke {
                Some(tempfile::tempdir()?)
            } else {
                None
            };
            let home = if let Some(t) = &tmp {
                t.path().to_owned()
            } else {
                // Keep the 2.x profile across the rename. The 1.x app uses "Dueting".
                app.path().data_dir()?.join("Dueting Rust")
            };
            let profile = match governance::lock_profile(&home) {
                Ok(file) => file,
                Err(message) => {
                    rfd::MessageDialog::new().set_title("Dueting").set_description(message).show();
                    handle.exit(1);
                    return Ok(());
                }
            };
            let mut ctl = Controller::new(home, emit, worker.cancel.clone())
                .map_err(std::io::Error::other)?;
            std::thread::Builder::new()
                .name("dueting-controller".into())
                .spawn(move || {
                    let _temporary_home = tmp;
                    let _profile_guard = profile;
                    if !smoke {
                        ctl.apply_startup_retention();
                    }
                    while let Ok(message) = rx.recv() {
                        match message {
                            Message::RecordError => {
                                ctl.recover_recording();
                                worker
                                    .recording
                                    .store(ctl.is_recording(), Ordering::Release);
                            }
                            Message::Action(m) => {
                                let result = ctl.dispatch(&m);
                                worker
                                    .recording
                                    .store(ctl.is_recording(), Ordering::Release);
                                worker.pending.fetch_sub(1, Ordering::AcqRel);
                                if let Err(e) = result {
                                    ctl.send(json!({"type":"warning","message":e}));
                                    if smoke {
                                        handle.exit(1);
                                    }
                                } else if smoke && m["action"] == "boot" {
                                    println!(
                                        "PASS: Tauri webview booted and requested local state"
                                    );
                                    handle.exit(0);
                                }
                            }
                        }
                    }
                })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Dueting 초기화 실패");
    app.run(move|handle,event|{
        if smoke||!bridge.busy(){return}
        match event{
            RunEvent::ExitRequested{api,..}=>api.prevent_exit(),
            RunEvent::WindowEvent{event:WindowEvent::CloseRequested{api,..},..}=>api.prevent_close(),
            _=>return,
        }
        let _=handle.emit("dueting",json!({"type":"warning","message":"녹음을 저장하거나 진행 중인 작업을 마친 후 종료하세요."}));
    });
}
