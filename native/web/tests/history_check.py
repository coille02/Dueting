import os
from pathlib import Path

from smoke import mount, sync_playwright


def check(page):
    errors = mount(page)

    def emit(kind, **payload):
        page.evaluate("e => window.emit(e)", dict(type=kind, **payload))

    def commands():
        return page.evaluate("commands.splice(0)")

    def click(action):
        page.locator(f'[data-go="{action}"]').first.click()

    a = dict(id="00000000-0000-4000-8000-000000000001", title="정산 회의", created=1700000000,
             state="done", quality="koasr", language="ko", duration=3723, peaks=[.1, .4],
             rows=[dict(id=0, start=0, end=2, a="본문", b="", text="본문", status="solo")])
    b = dict(a, id="00000000-0000-4000-8000-000000000002", title='운영 회의 <img src=x> "B"' * 4,
             state="ready", rows=[])
    commands()
    emit("prefs", opts=dict(quality="koasr", language="ko", model="", glossary=""),
         keySource="", ready=dict(a=True, b=True), jira=dict(mode="off"))
    emit("state", session=a, history=[a, b], sourceVersion="v1")
    trigger = page.get_by_role("button", name=b["title"] + " 기록 메뉴")
    menu = page.get_by_role("menu")
    heading = page.locator("#docHead h1")
    assert trigger.is_visible() and "⋯" in trigger.inner_text()
    assert not page.locator("#history img").count()
    assert page.locator("#history").evaluate("el => el.scrollWidth <= el.clientWidth")
    assert page.locator("#history small").evaluate_all(
        "els => els.length === 2 && els.every(x => x.clientWidth >= x.scrollWidth)")
    assert heading.inner_text() == a["title"]
    trigger.press("Enter")
    assert menu.is_visible()
    assert menu.get_by_role("menuitem").all_inner_texts() == ["회의 이름 변경", "Finder에서 보기", "휴지통으로 이동"]
    page.keyboard.press("Escape")
    assert trigger.evaluate("el => document.activeElement === el")
    trigger.press("Space")
    page.keyboard.press("ArrowDown")
    page.keyboard.press("Enter")
    assert commands() == [dict(action="historyReveal", sessionId=b["id"])]
    trigger.click()
    click("historyRename")
    field = page.get_by_role("textbox", name="회의 이름", exact=True)
    assert field.input_value() == b["title"]
    field.fill("   ")
    assert page.locator("[data-go=historySave]").is_disabled()
    field.press("Escape")
    assert commands() == []
    trigger.click()
    click("historyRename")
    field.fill("저장 전 기록이 바뀜")
    emit("state", session=a, history=[a, b], sourceVersion="v2")
    assert not page.locator("#historyRename").is_visible()
    page.locator("[data-go=historySave]").evaluate("el => el.click()")
    assert commands() == []
    trigger.click()
    click("historyRename")
    field.fill("  제품 회의  ")
    field.press("Enter")
    assert commands() == [dict(action="historyRename", sessionId=b["id"], value="제품 회의")]
    page.get_by_role("button", name="정산 회의 기록 메뉴").click()
    click("historyRename")
    field.fill("정산 회의 수정")
    emit("history", history=[a, dict(b, title="제품 회의")])
    assert field.is_visible() and field.input_value() == "정산 회의 수정"
    field.press("Enter")
    assert commands() == [dict(action="historyRename", sessionId=a["id"], value="정산 회의 수정")]
    page.get_by_role("button", name="제품 회의 기록 메뉴").click()
    click("historyRename")
    field.fill("다음 회의")
    a = dict(a, title="정산 회의 수정")
    emit("state", session=a, history=[a, dict(b, title="제품 회의")], sourceVersion="v3")
    assert field.is_visible() and field.input_value() == "다음 회의"
    emit("history", history=[a])
    assert not field.is_visible() and commands() == []
    emit("history", history=[a, dict(b, title="제품 회의")])
    assert heading.inner_text() == a["title"]
    trigger = page.get_by_role("button", name="제품 회의 기록 메뉴")
    trigger.click()
    page.mouse.click(500, 30)
    assert not menu.is_visible() and commands() == []
    trigger.click()
    click("historyTrash")
    assert commands() == [dict(action="historyTrash", sessionId=b["id"])]
    assert heading.inner_text() == a["title"]
    click("trash")
    assert commands() == [dict(action="trash", sessionId=a["id"])]
    click("edit")
    trigger.click()
    click("trash")
    assert not menu.is_visible() and commands() == []
    click("undo")
    click("rename")
    trigger.click()
    click("trash")
    assert not menu.is_visible() and commands() == []
    page.press("#renameField", "Escape")

    trigger.click()
    emit("busy", job="transcribe")
    assert not page.locator("#historyMenu").is_visible()
    page.locator("[data-go=historyTrash]").evaluate("el => el.click()")
    emit("busy", job="")
    emit("busy", job="status")
    trigger.click()
    assert not menu.is_visible()
    emit("busy", job="")
    emit("pending")
    assert trigger.is_disabled()
    emit("recording", seconds=7, level=.1, paused=True)
    assert trigger.is_disabled() and commands() == []
    emit("recorded")
    emit("state", session=a, history=[a, dict(b, title="제품 회의")], sourceVersion="v1")
    emit("history", history=[a])
    assert not trigger.count() and heading.inner_text() == a["title"]
    assert page.locator("#history [data-go=load]").count() == 1
    click("load")
    assert commands() == [dict(action="load", value=a["id"])]
    many = [dict(b, id=f"00000000-0000-4000-8000-{i:012d}", title=f"회의 {i}") for i in range(30)]
    emit("state", session={}, history=many)
    for action in ["historyReveal", "historyTrash"]:
        page.get_by_role("button", name="회의 1 기록 메뉴", exact=True).dblclick(delay=45)
        assert menu.is_visible()
        page.locator(f'[data-go="{action}"]').dblclick(delay=55)
        sent = commands()
        assert sent == [dict(action=action, sessionId=many[1]["id"])], sent
    page.get_by_role("button", name="회의 29 기록 메뉴", exact=True).click()
    bounds = page.locator("#historyMenu").bounding_box()
    assert 0 <= bounds["y"] and bounds["y"] + bounds["height"] <= page.viewport_size["height"]
    click("historyTrash")
    assert commands() == [dict(action="historyTrash", sessionId=many[-1]["id"])]
    emit("state", session={}, history=[a])
    page.check("#systemAudio")
    click("load")
    assert commands() == [dict(action="load", value=a["id"])]
    emit("state", session=a, history=[a])
    click("historyMenu")
    click("historyTrash")
    assert commands() == [dict(action="historyTrash", sessionId=a["id"])]
    emit("state", session={}, history=[])
    assert page.is_checked("#roomAudio") and not page.is_checked("#separateTracks")
    assert not errors, errors


def check_swift_history_load_only(page):
    page.add_init_script("""window.messages = [];
        window.webkit = { messageHandlers: { native: {postMessage: m => messages.push(m)} } }""")
    page.goto((Path(__file__).resolve().parents[3] / "ui/index.html").as_uri())
    page.evaluate("""window.receive({type:'state',session:{},history:[
        {id:'a',title:'이전 기록',created:1700000000,duration:120}]})""")
    assert not page.locator("[data-go=historyMenu]").count()
    page.locator("#history [data-go=load]").click()
    assert page.evaluate("messages.at(-1)") == dict(action="load", value="a")


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        for width, height in ((920, 575), (1120, 740)):
            check(browser.new_page(offline=True, viewport=dict(width=width, height=height)))
        check_swift_history_load_only(browser.new_page(offline=True))
        browser.close()
        print("Recent meeting actions, keyboard, stale and busy targets, small windows and legacy controls passed")
