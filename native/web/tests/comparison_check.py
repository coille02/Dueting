"""Check the bundled Clean/Verbatim dialog with local-only mocked Tauri events."""
import os

from smoke import mount, sync_playwright


def check(page):
    errors = mount(page)

    def send(kind, **data):
        page.evaluate("e => window.emit(e)", dict(type=kind, **data))

    def last():
        return page.evaluate("commands.at(-1)")

    rows = [dict(id=i, start=i * 5, end=(i + 1) * 5, a="결제 요청", b="", bSkipped=True,
                 text="직접 수정한 결제", status="manual") for i in range(21)]
    doc = dict(id="sample", duration=105, rows=rows, state="done", quality="koasr",
               language="ko", title="비교", created=1700000000, peaks=[0.1])
    send("prefs", opts=dict(quality="koasr", language="ko", glossary="", model=""),
         ready=dict(a=True), keySource="", jira=dict(mode="off"))
    compare = page.locator("[data-go=compareStyles]")
    dialog = page.locator("#comparisonDialog[open]")
    for change in (dict(quality="qwen"), dict(quality="koasr_dual"), dict(state="partial"),
                   dict(asrStats=dict(models=[dict(status="failed")])),
                   dict(rows=[dict(rows[0], a="", b="결제 요청")])):
        send("state", session={**doc, **change}, history=[], sourceVersion="v0")
        assert not compare.count()

    send("state", session=doc, history=[], sourceVersion="v1")
    compare.click()
    assert last() == dict(action="compareStyles", id="sample", sourceVersion="v1")
    send("busy", job="compareStyles")
    lines = [r["a"] for r in rows]
    lines[1] = "어 결제 <img> 요청"
    lines[-1] = ""
    event = dict(id="sample", sourceVersion="v1", lines=lines, elapsedMs=1572, mode="verbatim")
    for change in (dict(sourceVersion="old"), dict(id="other"), dict(mode="clean")):
        send("styleComparison", **{**event, **change})
        assert not dialog.count()
    send("styleComparison", **event)
    send("busy", job="")
    text = dialog.inner_text()
    assert "1.6초" in text and "21개 중 2개" in text and "직접 수정" not in text
    assert "정리본 (Clean) · 기존" in text and "발화 그대로 (Verbatim) · 재전사" in text
    assert dialog.locator(".segment").count() == 2
    assert "인식 결과 없음" in text and "<img>" in text and not dialog.locator("img").count()
    assert dialog.locator("mark").first.inner_text() == "어"
    dialog.locator("[data-play]").first.click()
    assert last() == dict(action="play", start=5, end=10)
    dialog.locator("input").uncheck()
    assert dialog.locator(".segment").count() == 20
    page.click("#comparisonNext")
    assert dialog.locator(".segment").count() == 1
    page.click("#comparisonPrev")
    assert dialog.locator("[data-play]").first.get_attribute("data-play") == "0"
    page.set_viewport_size({"width": 515, "height": 580})
    assert dialog.evaluate("el => el.scrollWidth <= el.clientWidth")
    assert dialog.locator(".candidates").first.evaluate("""el =>
        el.children[1].offsetTop > el.children[0].offsetTop""")
    send("minutesSaved", id=doc["id"], minutes="회의록", sourceVersion="v2")
    page.wait_for_selector("#comparisonDialog", state="detached")
    page.set_viewport_size({"width": 920, "height": 575})
    assert "직접 수정한 결제" in page.inner_text("#rows")

    # A canceled job must allow retry and ignore responses after cancellation.
    compare.click()
    assert last()["sourceVersion"] == "v2"
    send("busy", job="compareStyles")
    page.click("#busyDialog [data-go=cancel]")
    assert last()["action"] == "cancel"
    send("busy", job="")
    send("styleComparison", **dict(event, sourceVersion="v2"))
    assert not dialog.count()

    # Saved Verbatim input must occupy the same column even with no differences.
    doc.update(quality="koasr_high", transcriptMode="verbatim")
    send("state", session=doc, history=[], sourceVersion="v3")
    compare.click()
    assert last() == dict(action="compareStyles", id="sample", sourceVersion="v3")
    send("styleComparison", **dict(event, sourceVersion="v3", mode="clean", lines=[r["a"] for r in rows]))
    assert "정리본 (Clean) · 재전사" in dialog.inner_text()
    assert "발화 그대로 (Verbatim) · 기존" in dialog.inner_text()
    assert dialog.locator("input").is_disabled() and dialog.locator(".segment").count() == 20
    page.keyboard.press("Escape")
    page.wait_for_selector("#comparisonDialog", state="detached")
    assert page.evaluate("commands.map(c => c.action).slice(1)") == [
        "compareStyles", "play", "compareStyles", "cancel", "compareStyles"]
    assert not errors, errors


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        check(browser.new_page(offline=True, viewport={"width": 920, "height": 575}))
        browser.close()
        print("Local Clean/Verbatim comparison, playback, cancellation and stale versions passed")
