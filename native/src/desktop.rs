// Serialize edits and disk/network work on one worker. Cancel never waits on it.
use super::*;
use std::sync::{atomic::AtomicUsize, mpsc};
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
fn dispatch(message: Value, state: tauri::State<'_, Arc<Bridge>>) -> Result<(), ()> {
    if s(&message, "action") == "cancel" {
        state.cancel.store(true, Ordering::Release);
        return Ok(());
    }
    state.pending.fetch_add(1, Ordering::AcqRel);
    if state.tx.send(Message::Action(message)).is_err() {
        state.pending.fetch_sub(1, Ordering::AcqRel);
        return Err(());
    }
    Ok(())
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
        .invoke_handler(tauri::generate_handler![dispatch])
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
                app.path().data_dir()?.join("Dueting Rust")
            };
            let mut ctl = Controller::new(home, emit, worker.cancel.clone())
                .map_err(std::io::Error::other)?;
            std::thread::Builder::new()
                .name("dueting-controller".into())
                .spawn(move || {
                    let _temporary_home = tmp;
                    while let Ok(message) = rx.recv() {
                        match message {
                            Message::RecordError => {
                                ctl.recover_recording();
                                worker
                                    .recording
                                    .store(ctl.audio.is_recording(), Ordering::Release);
                            }
                            Message::Action(m) => {
                                let result = ctl.dispatch(&m);
                                worker
                                    .recording
                                    .store(ctl.audio.is_recording(), Ordering::Release);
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
