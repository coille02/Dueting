// No keychain, UI, file pickers or external actions during Linux controller tests.
use super::*;
pub fn secret(_: &str) -> Option<String> {
    None
}
pub fn store(_: &str, _: &str) -> Res<()> {
    Err("키체인 없음".into())
}
pub fn confirm(_: &str, _: &str) -> bool {
    false
}
pub fn choose_ca() -> Option<String> {
    None
}
pub fn models() -> Option<String> {
    None
}
pub fn media() -> Option<PathBuf> {
    None
}
pub fn export(_: &str, _: &str) -> Option<PathBuf> {
    None
}
pub fn open(_: &str) -> Res<()> {
    Err("Finder 없음".into())
}
pub fn reveal(_: &Path) -> Res<()> {
    Err("Finder 없음".into())
}
pub fn remove(_: &Path) -> Res<()> {
    Err("휴지통 없음".into())
}
pub fn copy(_: &str) -> Res<()> {
    Err("클립보드 없음".into())
}
