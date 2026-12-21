"""Exercise speaker assignment in the built UI. No native dispatch or network."""
import os

from smoke import mount, sync_playwright, wait_for_ui


def check(page):
    errors = mount(page)

    def send(kind, **data):
        page.evaluate("e => window.emit(e)", dict(type=kind, **data))

    def last():
        return page.evaluate("commands.at(-1)")

    rows = [dict(id=i, start=i * 5, end=(i + 1) * 5, a="결제", b="", bSkipped=True,
                 text="결제", status="solo") for i in range(21)]
    rows[0]["speaker"] = "김 담당"
    doc = dict(id="sample", duration=105, rows=rows, state="done", quality="koasr",
               language="ko", title="검증", created=1700000000, peaks=[0.1])
    send("state", session=doc, history=[], sourceVersion="v1")
    assert not page.locator("[data-go=speakers]").count()
    send("prefs", opts=dict(quality="koasr", language="ko", glossary="", model=""),
         speakerSupport=True, ready=dict(a=True), keySource="", jira=dict(mode="off"))
    page.click("[data-go=speakers]")
    page.click("#speakerAnalyze")
    assert last() == dict(action="suggestSpeakers", id=doc["id"], sourceVersion="v1", count=2)
    page_rows = page.locator(".speakerLine")
    assert page_rows.count() == 20
    page_rows.first.locator("button").click()
    assert last() == dict(action="play", start=0, end=5)
    data = [dict(group="A"), dict(group="A"), dict(group="<img>"), dict(overlap=True)]
    data += [{}] * (len(rows) - len(data))
    send("speakerSuggestions", id="other", sourceVersion="v1", candidates=data)
    send("speakerSuggestions", id=doc["id"], sourceVersion="old", candidates=data)
    assert not page.locator("#speakerMap input").count()
    send("speakerSuggestions", id=doc["id"], sourceVersion="v1", candidates=data)
    assert page.is_disabled("#speakerSave") and not page.locator("#speakerDialog img").count()
    page.locator("#speakerMap input").first.fill("이 담당")
    page.click("#speakerMap button")
    assert "김 담당 00:05" in page.inner_text("#speakerSummary")
    assert page.input_value("[aria-label='2번 화자']") == "이 담당"
    assert page_rows.nth(3).locator("input[type=checkbox]").is_checked()
    page.fill("[aria-label='3번 화자']", "직접 <img>")
    page.click("#speakerNext")
    page.fill("[aria-label='21번 화자']", "이 담당")
    assert "이 담당 00:10" in page.inner_text("#speakerSummary")
    page.click("#speakerPrev")
    page.click("#speakerSave")
    cmd = last()
    assert cmd["action"] == "saveSpeakers" and cmd["sourceVersion"] == "v1"
    assert [x["speaker"] for x in cmd["labels"][:4]] == ["김 담당", "이 담당", "직접 <img>", ""]
    assert cmd["labels"][3]["overlap"] and len(cmd["labels"]) == 21
    send("warning", message="저장 실패")
    assert not page.is_disabled("#speakerSave")
    page.click("#speakerSave")
    for label, row in zip(cmd["labels"], rows):
        row.update(speaker=label["speaker"], speakerOverlap=label["overlap"])
    send("state", session=doc, history=[], sourceVersion="v2")
    assert not page.locator("#speakerDialog").count()
    assert "직접 <img>" in page.inner_text("#rows") and not page.locator("#rows img").count()
    assert "동시 발화" in page.inner_text("#rows")
    send("minutesSaved", id=doc["id"], minutes="## 결론", sourceVersion="v3")
    page.click("[data-go=speakers]")
    page.click("#speakerRename summary")
    page.select_option("#speakerRename select", "이 담당")
    page.fill("#speakerRename input", "이 엔지니어")
    page.click("#speakerRename button")
    assert "이 엔지니어 00:10" in page.inner_text("#speakerSummary")
    rttm = "SPEAKER rec 1 1 3 <NA> <NA> A"
    page.set_input_files("#speakerDialog input[type=file]", dict(
        name="sample.rttm", mimeType="text/plain", buffer=rttm.encode()))
    wait_for_ui(page, "commands.at(-1).rttm")
    assert last() == dict(action="suggestSpeakers", id=doc["id"], sourceVersion="v3", rttm=rttm)
    page.click("#speakerCancel")
    assert "이 엔지니어" not in page.inner_text("#rows")
    assert not errors, errors


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        check(browser.new_page(offline=True, viewport={"width": 920, "height": 575}))
        browser.close()
        print("Local speaker suggestions, mapping, overlap, playback and stale versions passed")
