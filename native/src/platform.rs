use super::*;
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use std::process::{Command, Stdio};

const SERVICE: &str = "local.dueting.rust";
pub fn secret(account: &str) -> Option<String> {
    String::from_utf8(get_generic_password(SERVICE, account).ok()?).ok()
}
pub fn store(account: &str, value: &str) -> Res<()> {
    if value.is_empty() {
        match delete_generic_password(SERVICE, account) {
            Err(e) if e.code() == -25300 => Ok(()),
            result => result,
        }
    } else {
        set_generic_password(SERVICE, account, value.as_bytes())
    }
    .map_err(|_| "키체인을 열 수 없습니다. 로그인 키체인을 확인하세요.".into())
}
pub fn confirm(title: &str, body: &str) -> bool {
    MessageDialog::new()
        .set_title(title)
        .set_description(body)
        .set_buttons(MessageButtons::OkCancel)
        .show()
        == MessageDialogResult::Ok
}
pub fn choose_ca() -> Option<String> {
    FileDialog::new()
        .set_title("추가로 신뢰할 CA 인증서 선택")
        .add_filter("PEM", &["pem", "crt", "cer"])
        .pick_file()?
        .into_os_string()
        .into_string()
        .ok()
}
pub fn models() -> Option<String> {
    FileDialog::new()
        .set_title("전사 모델이 들어 있는 상위 폴더 선택")
        .pick_folder()?
        .into_os_string()
        .into_string()
        .ok()
}
pub fn media() -> Option<PathBuf> {
    FileDialog::new()
        .set_title("녹음 파일 가져오기")
        .add_filter(
            "오디오 및 동영상",
            &[
                "wav", "mp3", "m4a", "flac", "aiff", "aif", "ogg", "mp4", "mov", "aac", "caf",
                "mkv", "webm", "opus",
            ],
        )
        .pick_file()
}
pub fn export(name: &str, ext: &str) -> Option<PathBuf> {
    FileDialog::new()
        .add_filter(ext, &[ext])
        .set_file_name(name)
        .save_file()
}
pub fn open(target: &str) -> Res<()> {
    if (target.starts_with('/') || target.starts_with("https://"))
        && Command::new("/usr/bin/open")
            .arg(target)
            .status()
            .is_ok_and(|x| x.success())
    {
        Ok(())
    } else {
        Err("Finder 또는 브라우저에서 열 수 없습니다.".into())
    }
}
pub fn reveal(path: &Path) -> Res<()> {
    if path.is_absolute()
        && Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .status()
            .is_ok_and(|status| status.success())
    {
        Ok(())
    } else {
        Err("Finder에서 회의 폴더를 표시할 수 없습니다.".into())
    }
}
pub fn remove(path: &Path) -> Res<()> {
    trash::delete(path).map_err(|_| "기록을 휴지통으로 옮기지 못했습니다.".into())
}
pub fn copy(text: &str) -> Res<()> {
    let write = || -> std::io::Result<bool> {
        let mut p = Command::new("/usr/bin/pbcopy")
            .env("LANG", "en_US.UTF-8")
            .stdin(Stdio::piped())
            .spawn()?;
        let r = p.stdin.take().unwrap().write_all(text.as_bytes());
        let status = p.wait()?;
        r?;
        Ok(status.success())
    };
    if write().unwrap_or(false) {
        Ok(())
    } else {
        Err("클립보드에 복사할 수 없습니다.".into())
    }
}
