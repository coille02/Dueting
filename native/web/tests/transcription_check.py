"""Exercise the integrated Tauri controls without device access."""
import os

from smoke import mount, sync_playwright


def check(page):
    errors = mount(page)

    def send(kind, **data):
        page.evaluate("e => window.emit(e)", dict(type=kind, **data))

    def expect(action, **data):
        actual = page.evaluate("commands.at(-1)")
        assert actual == dict(action=action, **data), actual

    def prefs(mode, style="clean", review=True):
        opts = dict(quality=mode, language="ko", glossary="", model="",
                    transcriptMode=style, reviewGlossary=review)
        send("prefs", opts=opts, ready=dict(a=True, b=True), keySource="", jira=dict(mode="off"))

    def fit():
        assert page.evaluate("""() => ['#workspace', '#document', '#home', '#docHead'].every(
            sel => {const el = document.querySelector(sel); return !el || el.scrollWidth <= el.clientWidth + 1})""")

    start = page.locator("#home [data-go=record]")
    refresh = page.locator("[data-go=inputDevice]")
    assert start.is_disabled() and refresh.is_disabled()
    send("busy", job="status")
    send("state", session={}, history=[])
    prefs("koasr")
    page.check("#systemAudio")
    send("warning", message="모델을 확인하세요.")
    assert start.is_disabled() and refresh.is_disabled() and "준비 중" in start.inner_text()
    send("busy", job="")
    assert start.is_enabled() and refresh.is_enabled() and "녹음 시작" in start.inner_text()
    assert page.evaluate("commands.splice(0)") == [dict(action="boot")]
    start.click()
    assert page.evaluate("commands.splice(0)") == [dict(action="record", systemAudio=True, separateTracks=True)]
    send("recordError", message="마이크 권한을 확인하세요.")
    style = page.locator("#home [data-opt=transcriptMode]")
    review = page.locator("#home [data-opt=reviewGlossary]")
    assert style.input_value() == "clean" and review.count() == 0
    style.select_option("verbatim")
    expect("opt", key="transcriptMode", value="verbatim")
    prefs("koasr_balanced", "verbatim")
    assert style.input_value() == "verbatim" and review.is_checked()
    review.uncheck()
    expect("opt", key="reviewGlossary", value=False)
    prefs("koasr_balanced", "verbatim", False)
    assert not review.is_checked()
    prefs("qwen")
    assert review.count() == style.count() == 0
    prefs("koasr_balanced")
    page.evaluate("commands.splice(0)")
    page.click("#home [data-go=pick]")
    send("busy", job="import")
    imported = dict(id="copy", title="회의 사본", state="ready", created=1700000000,
                    duration=5, peaks=[.2], rows=[])
    send("state", session=imported, history=[imported])
    send("busy", job="")
    assert page.evaluate("commands.splice(0)") == [dict(action="pick", value="")]
    picker = page.locator("#docConfig").get_by_role("combobox", name="기본 전사 모드")
    assert picker.input_value() == "koasr_balanced"
    assert page.is_checked("#docConfig [value=koasr_balanced][type=radio]")
    fit()
    picker.select_option("koasr")
    assert page.evaluate("commands.splice(0)") == [dict(action="opt", key="quality", value="koasr")]
    prefs("koasr")
    send("state", session={}, history=[imported])
    assert page.is_checked("#homeConfig input[value=koasr]")
    prefs("koasr_balanced")
    room = page.get_by_role("radio", name="회의실·대면")
    meet = page.get_by_role("radio", name="이 Mac에서 Meet 재생")
    split = page.locator("#separateTracks")
    assert room.is_checked() and not meet.is_checked() and not split.is_visible()
    assert "표준" in page.inner_text("#roomHint") and "동의" in page.inner_text(".consent")
    assert "마이크 녹음 1개" in page.inner_text("#captureFiles")
    assert "확인 불가" in page.inner_text(".deviceInfo")
    page.click("[data-go=inputDevice]")
    expect("inputDevice", value="")
    send("inputDevice", name="USB <img> Mic")
    assert page.inner_text("#defaultMic") == "USB <img> Mic"
    meet.check()
    assert split.is_checked() and "WAV 3개" in page.inner_text("#captureFiles")
    assert "다른 앱" in page.inner_text("#captureNotice")
    assert "음성 분리" in page.inner_text("#meetHint")
    room.check()
    assert not split.is_visible() and not split.is_checked()
    assert not page.is_visible("#captureNotice")
    meet.check()
    assert split.is_checked()
    fit()
    page.evaluate("commands.splice(0)")
    start.dblclick(delay=45)
    sent = page.evaluate("commands.splice(0)")
    assert sent == [dict(action="record", systemAudio=True, separateTracks=True)], sent
    assert start.is_disabled()
    send("recordError", message="Mac 소리에 접근할 수 없습니다.")
    assert start.is_enabled() and room.is_checked()
    meet.check()
    start.press("Enter")
    expect("record", systemAudio=True, separateTracks=True)
    assert not split.is_checked() and not split.is_visible() and room.is_checked()
    send("pending", systemAudio=True)
    mic, mac = page.locator("#micLevel"), page.locator("#systemLevel")
    assert not mic.is_visible() and not mac.is_visible()
    running = dict(systemAudio=True, separateTracks=True, seconds=1, diskSeconds=360, level=0.4)
    send("recording", **running)
    assert "분리" in page.inner_text("#recTitle") and "6분" in page.inner_text("#captureHealth")
    assert not mic.is_visible() and not mac.is_visible()
    assert "확인 불가" in page.inner_text("#recordMic")
    assert page.inner_text("#micMode") == "확인 불가"
    for mode, label in [("standard", "표준"), ("voiceIsolation", "음성 분리"),
                        ("wideSpectrum", "와이드 스펙트럼"), ("future", "확인 불가")]:
        send("recording", **running, micMode=mode)
        assert page.inner_text("#micMode") == label and page.is_hidden("#isolationNotice")
    send("recording", **running, micLevel=0, systemLevel=.8, inputDevice="외장 마이크")
    assert page.inner_text("#recordMic") == "외장 마이크"
    assert mic.is_visible() and mac.is_visible()
    assert mic.evaluate("m => m.value") == 0 and mac.evaluate("m => m.value") == .8
    send("recording", **running, paused=True, micLevel=.5, systemLevel=.2)
    assert not mic.is_visible() and not mac.is_visible()
    assert "일시정지" in page.inner_text("#captureInputs")
    send("recording", **running, micLevel=.3, systemLevel=0)
    assert mic.evaluate("m => m.value") == .3 and mac.evaluate("m => m.value") == 0
    fit()
    send("recorded")

    models = [
        dict(label="KoASR Nano 450M", status="ok", elapsedMs=1815, peakRssBytes=1048576000,
             selected=2, actual=1, missing=1, skipped=0),
        dict(label="Qwen3-ASR 1.7B", status="skipped", elapsedMs=None, peakRssBytes=None,
             selected=0, actual=0, missing=0, skipped=2)]
    stats = dict(elapsedMs=2345, models=models, reviewGlossary=True, glossaryMatches=1, repeatChecks=1)
    r = dict(id=0, start=0, end=4, a="결제", text="결제", b="승인", status="check", glossaryCheck=True)
    doc = dict(id="team", title="정산 검토", quality="koasr_balanced", state="done",
               transcriptMode="verbatim", duration=8, language="ko", peaks=[.1, .3],
               created=1700000000, rows=[r, dict(r, id=1, start=4, end=8, a="", glossaryCheck=False)],
               asrStats=stats, separateTracks=True)

    def state(meeting, tracks):
        send("state", session=meeting, sourceVersion="v1", history=[], tracks=tracks)

    state(doc, ["microphone", "system", "../../anything"])
    page.click(".asrReport summary")
    report = page.inner_text(".asrReport")
    assert all(x in report for x in ("2.3초", "발화 그대로", "1.8초", "1000 MiB", "건너뜀", "—", "용어집 일치 1구간", "이전 전사와 다름 1구간"))
    assert "용어집 일치" in page.inner_text("#rows") and "undefined" not in report
    assert "선정 사유" not in report
    selected = [models[0], dict(models[1], status="failed", selected=2, attempted=1,
                                actual=1, missing=1, skipped=0,
                                selectionReasons={"action": 1, "glossary": 1, "term": "<img>", "untrusted": 1})]
    state(dict(doc, asrStats=dict(stats, models=selected)), ["microphone", "system"])
    page.click(".asrReport summary")
    report = page.inner_text(".asrReport")
    for phrase in ("Qwen 처리 1/2구간 (50.0%)", "선정 사유", "동작·결정·담당 1", "용어집 추가 1"):
        assert phrase in report, report
    assert "untrusted" not in report and not page.locator(".asrReport img").count()
    assert page.locator("#listenTrack option").count() == 3
    fit()
    page.select_option("#listenTrack", "microphone")
    page.click("#playButton")
    expect("play", id="team", track="microphone", start=0)
    send("playback", playing=True, seconds=2)
    page.select_option("#listenTrack", "system")
    expect("stop")
    send("playback", playing=False, seconds=2)
    page.click("#rows article:first-child [data-go=segment]")
    expect("play", id="team", track="system", start=0, end=4)
    state(doc, ["microphone"])
    assert page.input_value("#listenTrack") == "mixed"
    page.select_option("#listenTrack", "microphone")
    fallback = [dict(models[0], status="unavailable", actual=0, missing=2),
                dict(models[1], status="ok", actual=2, selected=2, skipped=0)]
    state(dict(doc, asrStats=dict(stats, models=fallback)), ["microphone"])
    assert "Qwen 단독" in page.inner_text(".asrReport summary")
    assert "발화 그대로" not in page.inner_text(".asrReport summary")
    assert not page.locator("#tools [data-go=compareStyles]").count()
    models[1].update(label="<img src=x>", status="failed", selected=1, missing=1, skipped=1)
    state(dict(doc, id="other"), ["microphone", "system"])
    assert page.input_value("#listenTrack") == "mixed"
    page.click(".asrReport summary")
    assert not page.locator(".asrReport img").count() and "실패" in page.inner_text(".asrReport")
    page.click("#playButton")
    expect("play", start=0)
    state(dict(doc, quality="qwen", separateTracks=False), [])
    assert not page.locator("#listenTrack").count()
    assert "발화 그대로" not in page.inner_text(".asrReport")
    assert not errors, errors


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        check(browser.new_page(offline=True, viewport={"width": 920, "height": 575}))
        browser.close()
        print("KoASR options, glossary selection, process statistics and separated track playback passed")
