use super::*;
use std::os::unix::fs::MetadataExt;

pub(super) fn handles(action: &str) -> bool {
    matches!(
        action,
        "rename" | "reveal" | "trash" | "historyRename" | "historyReveal" | "historyTrash"
    )
}

fn trash_prompt(doc: &Value) -> Res<String> {
    let created =
        chrono::DateTime::from_timestamp(doc["created"].as_f64().ok_or(MISSING)? as i64, 0)
            .ok_or(MISSING)?
            .with_timezone(&chrono::Local);
    let seconds = doc["duration"]
        .as_f64()
        .filter(|v| *v >= 0.0)
        .ok_or(MISSING)? as u64;
    let title = doc["title"]
        .as_str()
        .ok_or(MISSING)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Ok(format!(
        "「{title}」\n{} · 길이 {:02}:{:02}:{:02}\n\n앱의 이 회의 폴더 전체를 Mac 휴지통으로 옮깁니다. 녹음, 분리 트랙, 전사문, 회의록과 Markdown 파일이 포함됩니다. 가져온 외부 원본은 유지됩니다.",
        created.format("%Y년 %-m월 %-d일 %H:%M"), seconds / 3600, seconds / 60 % 60, seconds % 60
    ))
}

impl Controller {
    pub(super) fn sessions_dir(&self) -> Res<PathBuf> {
        let root = self.home.join("Sessions");
        if [&self.home, &root]
            .iter()
            .all(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        {
            Ok(root)
        } else {
            Err(MISSING.into())
        }
    }

    pub(super) fn record_action(
        &mut self,
        m: &Value,
        confirm: impl FnOnce(&str, &str) -> bool,
        trash: impl FnOnce(&Path) -> Res<()>,
        reveal: impl FnOnce(&Path) -> Res<()>,
    ) -> Res<()> {
        let action = s(m, "action");
        let id = s(m, "sessionId");
        let active = self.current["id"] == id;
        if !active && matches!(action, "rename" | "trash" | "reveal") {
            return Err("다른 회의로 전환되어 작업을 중단했습니다.".into());
        }
        let dir = self.folder(id)?;
        let mut doc = self.load(id)?;
        match action {
            "historyReveal" => return reveal(&dir),
            "reveal" => return platform::open(dir.to_str().ok_or(MISSING)?),
            "historyRename" | "rename" => {
                let title = s(m, "value").trim();
                if title.is_empty()
                    || title.chars().count() > 150
                    || title.contains(char::is_control)
                {
                    return Err("회의 이름을 1자 이상 150자 이내로 입력하세요.".into());
                }
                doc["title"] = title.into();
                let bytes = doc.to_string();
                atomic(&dir.join("session.json"), bytes.as_bytes())?;
                let result = if doc["rows"].as_array().is_some_and(|rows| !rows.is_empty()) {
                    documents::sync(&doc, &dir)
                } else {
                    Ok(())
                };
                if active {
                    self.session_digest.set(Some(Sha256::digest(bytes).into()));
                    self.current = doc;
                }
                self.refresh_record(active);
                result?;
                self.notice("회의 이름을 변경했습니다.");
            }
            "historyTrash" | "trash" => {
                let identity = || {
                    let meta = fs::symlink_metadata(&dir).map_err(|_| MISSING)?;
                    meta.is_dir()
                        .then(|| (meta.dev(), meta.ino()))
                        .ok_or(MISSING)
                };
                let original = identity()?;
                if !confirm("이 회의를 휴지통으로 옮길까요?", &trash_prompt(&doc)?) {
                    return Ok(());
                }
                // The folder may be replaced in Finder while the confirmation is open.
                if self.load(id)? != doc || identity()? != original {
                    return Err("회의 기록이 변경되어 이동하지 않았습니다.".into());
                }
                if active {
                    self.audio.stop();
                }
                trash(&dir)?;
                if active {
                    self.current = json!({});
                }
                self.refresh_record(active);
                self.notice("회의 폴더를 휴지통으로 옮겼습니다.");
            }
            _ => return Err(MISSING.into()),
        }
        Ok(())
    }

    fn refresh_record(&self, active: bool) {
        if active {
            self.state();
        } else {
            self.send(json!({"type":"history","history":self.history()}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Controller, String, String) {
        let home = tempfile::tempdir().unwrap();
        let mut app =
            Controller::new(home.path().into(), Arc::new(|_| {}), Arc::new(false.into())).unwrap();
        let mut create = |title| {
            let wav = app.begin(title).unwrap();
            fs::write(wav, "앱 녹음").unwrap();
            app.current["state"] = "done".into();
            app.current["created"] = 1700000000.into();
            app.current["duration"] = 3723.5.into();
            app.current["rows"] = json!([{"id":0,"text":"본문","start":0,"end":2}]);
            app.current["minutes"] = "회의록 본문".into();
            app.save().unwrap();
            s(&app.current, "id").to_owned()
        };
        let b = create("운영 회의");
        let a = create("정산 회의");
        (home, app, a, b)
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn toolbar_never_falls_back_to_the_current_session() {
        let (_home, mut app, a, b) = fixture();
        for id in [Value::Null, json!(""), json!(b), json!("../other")] {
            assert!(app
                .dispatch(&json!({"action":"trash","sessionId":id}))
                .is_err());
        }
        assert_eq!(app.load(&a).unwrap()["title"], "정산 회의");
    }

    fn unexpected(_: &Path) -> Res<()> {
        panic!("unexpected Finder or Trash request")
    }

    #[test]
    fn operate_on_b_while_a_stays_open() {
        let (home, mut app, a, b) = fixture();
        let (tx, rx) = std::sync::mpsc::channel();
        app.emit = Arc::new(move |event| tx.send(event).unwrap());
        let before = app.current.clone();
        let external = home.path().join("import.wav");
        fs::write(&external, "외부 원본").unwrap();
        let dir = app.folder(&b).unwrap();
        for filename in ["microphone.wav", "system.wav"] {
            fs::write(dir.join(filename), "분리 트랙").unwrap();
        }
        let rename = |title: &str| json!({"action":"historyRename","sessionId":b,"value":title});
        for bad in ["  ", &"가".repeat(151), "가\n나"] {
            assert!(app.dispatch(&rename(bad)).is_err());
        }
        app.dispatch(&rename("  새 회의  ")).unwrap();
        assert_eq!(app.current, before);
        assert_eq!(app.load(&b).unwrap()["title"], "새 회의");
        assert!(fs::read_to_string(dir.join("Markdown/회의록.md"))
            .unwrap()
            .contains("새 회의"));
        let event = rx.try_recv().unwrap();
        assert_eq!(event["type"], "history");
        assert!(event["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == b && row["title"] == "새 회의"));
        let mut shown = false;
        app.record_action(
            &json!({"action":"historyReveal","sessionId":b,"path":external}),
            |_, _| panic!(),
            unexpected,
            |path| {
                assert_eq!(path, dir);
                shown = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(shown);
        let trash = json!({"action":"historyTrash","sessionId":b,"path":external});
        let moved = home.path().join("fake-trash");
        app.record_action(
            &trash,
            |_, body| {
                for expected in [
                    "새 회의",
                    "2023년 11월",
                    "01:02:03",
                    "폴더 전체",
                    "녹음",
                    "분리 트랙",
                    "전사문",
                    "회의록",
                    "Markdown",
                    "가져온 외부 원본은 유지",
                ] {
                    assert!(body.contains(expected), "{body}");
                }
                assert!(!body.contains("정산 회의"));
                true
            },
            |path| {
                assert_eq!(path, dir);
                fs::rename(path, &moved).unwrap();
                Ok(())
            },
            unexpected,
        )
        .unwrap();
        assert_eq!(app.current, before);
        assert_eq!(app.load(&a).unwrap(), before);
        assert!(app.load(&b).is_err());
        for filename in [
            "audio.wav",
            "microphone.wav",
            "system.wav",
            "session.json",
            "Markdown/회의록.md",
        ] {
            assert!(moved.join(filename).is_file());
        }
        assert_eq!(fs::read_to_string(external).unwrap(), "외부 원본");
        let event = rx.try_iter().find(|v| v["type"] == "history").unwrap();
        assert_eq!(event["history"].as_array().unwrap().len(), 1);
        assert_eq!(event["history"][0]["id"], a);
    }

    #[test]
    fn toolbar_cancel_failure_and_success_affect_only_active_record() {
        let (home, mut app, a, b) = fixture();
        let request = json!({"action":"trash","sessionId":a});
        app.record_action(&request, |_, _| false, unexpected, unexpected)
            .unwrap();
        assert!(app
            .record_action(&request, |_, _| true, |_| Err("취소".into()), unexpected)
            .is_err());
        assert_eq!(app.current, app.load(&a).unwrap());
        let moved = home.path().join("fake-trash");
        app.record_action(
            &request,
            |_, body| body.contains("정산 회의"),
            |path| {
                fs::rename(path, &moved).unwrap();
                Ok(())
            },
            unexpected,
        )
        .unwrap();
        assert_eq!(app.current, json!({}));
        assert!(moved.join("session.json").is_file());
        assert!(app.load(&a).is_err());
        assert!(app.load(&b).is_ok());
    }

    #[test]
    fn refuses_invalid_ids_mismatched_metadata_and_redirected_paths() {
        use std::os::unix::fs::symlink;
        let (home, mut app, a, b) = fixture();
        let mut reject = |id: &str| {
            for action in ["historyRename", "historyReveal", "historyTrash"] {
                assert!(app
                    .record_action(
                        &json!({"action":action,"sessionId":id,"value":"이름"}),
                        |_, _| panic!(),
                        unexpected,
                        unexpected
                    )
                    .is_err());
            }
        };
        for id in [
            "",
            "../other",
            &format!("{a}/.."),
            &Uuid::new_v4().to_string(),
        ] {
            reject(id)
        }
        let root = home.path().join("Sessions");
        let dir = root.join(&b);
        let file = dir.join("session.json");
        let other = home.path().join("external.json");
        fs::rename(&file, &other).unwrap();
        symlink(&other, &file).unwrap();
        reject(&b);
        fs::rename(&file, home.path().join("link")).unwrap();
        fs::copy(root.join(&a).join("session.json"), &file).unwrap();
        reject(&b);
        fs::rename(&other, &file).unwrap();
        let outside = home.path().join("external");
        fs::rename(&dir, &outside).unwrap();
        symlink(&outside, &dir).unwrap();
        reject(&b);
        let sessions = home.path().join("other-sessions");
        fs::rename(&root, &sessions).unwrap();
        symlink(&sessions, &root).unwrap();
        reject(&a);
        assert_eq!(
            read(&outside.join("session.json")).unwrap()["title"],
            "운영 회의"
        );
    }

    #[test]
    fn trashing_an_import_only_moves_its_app_copy() {
        let (home, mut app, a, _) = fixture();
        let external = home.path().join("외부 원본.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut file = hound::WavWriter::create(&external, spec).unwrap();
        for _ in 0..16000 {
            file.write_sample(50i16).unwrap();
        }
        file.finalize().unwrap();
        let before = fs::read(&external).unwrap();
        app.import(&external).unwrap();
        let request = json!({"action":"historyTrash","sessionId":app.current["id"]});
        app.dispatch(&json!({"action":"load","value":a})).unwrap();
        let moved = home.path().join("fake-trash");
        app.record_action(
            &request,
            |_, body| body.contains("외부 원본") && body.contains("00:00:01"),
            |path| {
                fs::rename(path, &moved).unwrap();
                Ok(())
            },
            unexpected,
        )
        .unwrap();
        assert!(moved.join("audio.wav").is_file());
        assert_eq!(fs::read(external).unwrap(), before);
        assert_eq!(app.current["id"], a);
    }

    #[test]
    fn rechecks_folder_identity_after_confirming() {
        let (home, mut app, a, b) = fixture();
        let dir = app.folder(&b).unwrap();
        let backup = home.path().join("original");
        assert!(app
            .record_action(
                &json!({"action":"historyTrash","sessionId":b}),
                |_, _| {
                    fs::rename(&dir, &backup).unwrap();
                    fs::create_dir(&dir).unwrap();
                    fs::copy(backup.join("session.json"), dir.join("session.json")).unwrap();
                    true
                },
                unexpected,
                unexpected
            )
            .is_err());
        assert_eq!(app.current["id"], a);
    }
}
