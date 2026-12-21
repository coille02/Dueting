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

    prefs("koasr")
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
    split = page.locator("#separateTracks")
    assert not split.is_visible()
    page.check("#systemAudio")
    split.check()
    page.uncheck("#systemAudio")
    assert not split.is_visible() and not split.is_checked()
    page.check("#systemAudio")
    split.check()
    fit()
    page.click("#home [data-go=record]")
    expect("record", systemAudio=True, separateTracks=True)
    assert not split.is_checked() and not split.is_visible() and not page.is_checked("#systemAudio")
    send("recording", systemAudio=True, separateTracks=True, seconds=1, diskSeconds=360, level=0.4)
    assert "분리" in page.inner_text("#recTitle") and "6분" in page.inner_text("#captureHealth")
    send("recorded")

    models = [
        dict(label="KoASR Nano 450M", status="ok", elapsedMs=1815, peakRssBytes=1048576000,
             selected=2, actual=1, missing=1, skipped=0),
        dict(label="Qwen3-ASR 1.7B", status="skipped", elapsedMs=None, peakRssBytes=None,
             selected=0, actual=0, missing=0, skipped=2)]
    stats = dict(elapsedMs=2345, models=models, reviewGlossary=True, glossaryMatches=1)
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
    assert all(x in report for x in ("2.3초", "발화 그대로", "1.8초", "1000 MiB", "건너뜀", "—", "용어집 일치 1구간"))
    assert "용어집 일치" in page.inner_text("#rows") and "undefined" not in report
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
