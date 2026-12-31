from smoke import mount


def check_summary_links(page):
    errors = mount(page)
    rows = [dict(id=i, start=i*10, end=i*10+5, a=t, b="", bSkipped=True, text=t, status="solo")
            for i, t in enumerate(["일정을 조율합니다.", "로그 보관 기간을 논의했습니다.",
                                   "로그 보관 비용을 논의했습니다."])]
    notes = ("## 안건\n- 로그 보관\n## 논의 내용\n- 로그 보관 기간 협의\n"
             "- 로그 보관 비용 검토\n- 무관한 안건\n- 일정을 조율합니다. 〔근거 00:00:00〕\n"
             "## 후속 작업\n- 로그 보관 | 지호 | 미기재")
    doc = dict(id="sources", title="회의", state="done", minutes=notes, rows=rows,
               duration=25, created=1700000000, quality="koasr", language="ko", peaks=[.1])
    page.evaluate("e => window.emit(e)", dict(type="state", session=doc, history=[doc], sourceVersion="a", minutesStale=False))
    page.locator("[data-go=minutes]").first.click()
    hint = page.locator("#sourceHint")
    hint.locator("summary").click()
    cards = hint.locator(".reviewRow")
    assert cards.count() == 5, hint.inner_text()
    assert cards.first.locator("button").count() == 2
    assert cards.nth(1).locator("button").count() == 1, cards.nth(1).inner_text()
    assert cards.nth(2).locator("button").count() == 1, cards.nth(2).inner_text()
    assert "후보" in cards.nth(1).inner_text()
    cards.nth(1).locator("button").first.click()
    assert page.evaluate("commands.at(-1)") == dict(action="play", start=10, end=15)
    cards.nth(2).locator("button").first.click()
    assert page.evaluate("commands.at(-1)") == dict(action="play", start=20, end=25)
    assert not cards.nth(3).locator("button").count()
    assert "후보" not in cards.nth(4).inner_text()
    assert page.locator("#documentText").first.input_value() == notes
    page.click("[data-go=leaveMinutes]")
    page.locator("#rows [data-go=edit]").nth(1).click()
    revised = "결제 승인 절차를 논의했습니다."
    page.locator("#rows textarea").fill(revised)
    page.click("#rows [data-go=save]")
    page.evaluate("e => window.emit(e)", dict(type="saved", sessionId=doc["id"], sourceVersion="b",
                  row=dict(rows[1], text=revised, status="manual"), minutesStale=False))
    page.click("[data-go=minutes]")
    page.fill("#documentText", "## 논의 내용\n- 로그 보관 기간 협의\n- 결제 승인 절차 협의")
    hint.locator("summary").click()
    assert rows[1]["text"] not in hint.inner_text()
    assert not cards.first.locator("button").count(), cards.first.inner_text()
    assert revised in cards.nth(1).inner_text()
    page.fill("#documentText", "## 안건\n- 로그 보관 비용\n- 보관 비용 조율\n- 로그 보관 기간\n- 보관 보관 검토"
              "\n- 승인 절차 협의\n- 승인 절차 검토 〔근거 00:00:00〕")
    for i in [1, 2, 3]:
        assert not cards.nth(i).locator("button").count(), cards.nth(i).inner_text()
    for i, start in [(0, 20), (4, 10), (5, 0)]:
        link = cards.nth(i).locator("button")
        assert link.count() == 1, cards.nth(i).inner_text()
        assert ("후보" in link.inner_text()) == (i != 5)
        link.click()
        assert page.evaluate("commands.at(-1)") == dict(action="play", start=start, end=start+5)
    page.fill("#documentText", "## 논의 내용\n- 로그 보관 2 건\n- 절차 승인 결제\n- 로그의 보관 비용")
    assert not cards.first.locator("button").count(), cards.first.inner_text()
    assert revised in cards.nth(1).inner_text()
    assert rows[2]["text"] in cards.nth(2).inner_text()
    assert not errors, errors

    rows = [dict(id=i, start=start, end=start+5, a=t, b="", bSkipped=True, text=t, status="solo")
            for i, (start, t) in enumerate([
                (670, "전달팀에서 다음 주에 인증서 발급을 테스트하겠습니다."),
                (2310, "북부 서버 56대 증설을 재검토하자고 제안했습니다."),
                (2450, "북부 서버 0.55대 증설을 재검토하자고 제안했습니다."),
                (2709, "북부 서버 55대를 증설하는 방안을 재검토하자고 제안했습니다."),
                (3000, "남부 서버 55대를 증설하는 방안을 재검토하자고 제안했습니다."),
                (3289, "진행 상황은 따로 보고드리겠습니다."),
                (3300, "담당은 운영팀입니다."),
                (3310, "파일 전송 한도 1 Gb"),
                (3320, "서버 사용률 변화 −5%"),
                (3330, "차주부터 인증서를 발급하겠습니다."),
                (3340, "백업 용량 1 GB"),
                (3350, "다음 주까지 패치 적용"),
            ])]
    notes = ("## 논의 내용\n- 차주 인증서 발급 테스트\n- 북부 서버 55 대 증설 재검토 제안\n"
             "- 북부 서버 150대 증설 재검토 제안\n- 북부 서버 55건 증설 재검토 제안\n"
             "- 진행 상황 별도 보고\n- 북부 서버 55대 철회\n"
             "## 후속 작업 (확인 필요)\n"
             "- 진행 상황은 따로 보고드리겠습니다 〔근거 00:54:49〕 〔근거 00:55:00〕 | 운영팀 | 미기재\n"
             "- 테스트 인증서 발급 차주 〔원문 대조 필요〕 | 미기재 | 미기재")
    page.click("[data-go=leaveMinutes]")
    page.click("#discardNotes [data-go=discardMinutes]")
    doc = dict(doc, id="sources15", minutes=notes, rows=rows, duration=3355)
    page.evaluate("e => window.emit(e)", dict(type="state", session=doc, history=[doc], sourceVersion="c", minutesStale=False))
    page.click("[data-go=minutes]")
    hint.locator("summary").click()
    assert cards.count() == 8, hint.inner_text()
    for i, start in [(0, 670), (1, 2709), (4, 3289), (7, 670)]:
        button = cards.nth(i).locator("button")
        assert button.count() == 1, cards.nth(i).inner_text()
        assert "후보" in button.inner_text()
        button.click()
        assert page.evaluate("commands.at(-1)") == dict(action="play", start=start, end=start+5)
    stamps = cards.nth(6).locator("button")
    assert stamps.count() == 2
    for pos, start in enumerate([3289, 3300]):
        button = stamps.nth(pos)
        assert "후보" not in button.inner_text()
        button.click()
        assert page.evaluate("commands.at(-1)") == dict(action="play", start=start, end=start+5)
    for i in [2, 3, 5]:
        assert not cards.nth(i).locator("button").count(), cards.nth(i).inner_text()
    assert not errors, errors

    page.fill("#documentText", "## 논의 내용\n- 파일 전송 한도 1GB\n- 서버 사용률 변화 5 %"
              "\n- 서버 사용률 변화 +5%\n- 다음주까지 인증서 발급\n- 차주부터 패치 적용"
              "\n- 파일 전송 한도 1Gb\n- 서버 사용률 변화 -5 %\n- 다음 주부터 인증서 발급"
              "\n- 백업 용량 1GB\n- 차주까지 패치 적용")
    assert cards.count() == 10, hint.inner_text()
    for i in range(5):
        assert not cards.nth(i).locator("button").count(), cards.nth(i).inner_text()
    for i, start in enumerate([3310, 3320, 3330, 3340, 3350], 5):
        button = cards.nth(i).locator("button")
        assert button.count() == 1, cards.nth(i).inner_text()
        button.click()
        assert page.evaluate("commands.at(-1)") == dict(action="play", start=start, end=start+5)
    assert not errors, errors
