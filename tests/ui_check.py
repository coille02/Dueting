"""Optional UI smoke test. Requires Playwright with Chromium, not part of the app."""
import os
from pathlib import Path
from playwright.sync_api import sync_playwright

def run():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv('CHROME_BIN'), headless=True)
        page = browser.new_page(viewport={"width": 960, "height": 635})
        page.set_default_timeout(3500)
        errors = []
        page.on("pageerror", lambda ex: errors.append(str(ex)))
        page.on("console", lambda msg: errors.append(msg.text) if msg.type=='error' else None)
        page.add_init_script("""
            window.calls = [];
            window.webkit={messageHandlers:{native:{postMessage(o){calls.push(o)}}}};
        """)
        page.goto((Path(__file__).resolve().parents[1] / 'ui' / 'index.html').as_uri())
        def send(**event):
            page.evaluate("e => window.receive(e)",event)
        def last(action):
            obj=page.evaluate("calls.at(-1)")
            assert obj["action"]==action,obj
            return obj
        def click(sel):
            page.locator(sel).first.click()
        last('boot')
        opts=dict(language="ko",quality="high",model="DeepSeek-V4.1-Flash-NVFP4",glossary="")
        send(type="state",history=[],session={})
        send(type="prefs",opts=opts,keySource="",ready=dict(a=False,b=False))
        click('#home [data-go=prepare]')
        last("prepare")
        send(type="busy",job="prepare")
        send(type="progress",progress=.1,stage="로컬 모델 다운로드")
        click('[data-go=cancel]')
        last('cancel')
        send(type="busy",job="")
        click('aside [data-go=settings]')
        page.fill('#baseURL','https://ai.example.com/v1')
        page.locator('#baseURL').blur()
        assert last('opt')['key']=='baseURL'
        opts["baseURL"]='https://ai.example.com/v1'
        options=page.locator("#model option").all_text_contents()
        assert set(options)=={"DeepSeek-V4.1-Flash-NVFP4","GLM-5.3-NVFP4","GLM-5.3-Flash-NVFP4"}
        page.select_option('#model','GLM-5.3-NVFP4')
        assert last("opt")['value']=='GLM-5.3-NVFP4'
        page.fill('#glossary','Ceph, OpenSearch')
        page.locator('#glossary').blur()
        assert last("opt")["key"]=="glossary"
        send(type="prefs",opts=opts,keySource="키체인",ready=dict(a=True,b=True))
        click('#pingBtn')
        last('ping')
        click('#prefs .footer button')
        click('[data-go=record]')
        last('record')
        send(type="pending")
        send(type="recording",paused=False,level=.8,seconds=10)
        assert page.inner_text("#recTime")=="00:00:10"
        click("#pauseBtn")
        last("pause")
        send(type="recording",paused=True,level=0,seconds=10)
        click("[data-go=finish]")
        last("finish")
        send(type="recorded",seconds=10)
        session=dict(id="sample",title="<script>throw Error('x')</script> 회의",state="ready",
                     created=1700000000,quality="high",language="ko",duration=10,rows=[],peaks=[.8,.2,.4]*80)
        send(type="state",history=[session],session=session)
        assert page.locator("#docHead script").count()==0
        click('#docConfig [data-go=transcribe]')
        last("transcribe")
        send(type="busy",job="transcribe")
        send(type="progress",stage="두 모델",progress=.7)
        send(type="count",total=2)
        session.update(state='done',rows=[
            dict(id=0,start=0,end=5,a='완료',b='완료',text='완료',status='match',reason='일치'),
            dict(id=1,start=5,end=10,a='15대',b='50대',text='15대',status='check',reason='숫자 확인')])
        send(type="state",history=[session],session=session)
        send(type="busy",job="")
        click("#tools [data-go=review]")
        last("review")
        click("[data-filter=pending]")
        assert page.locator(".segment").count()==1
        click("[data-go=segment]")
        assert last("play")['start']==5
        send(type="playback",seconds=5.9,playing=True)
        click('#playButton')
        last('stop')
        click('[data-pick=b]')
        assert last("edit")["value"]=='50대'
        send(type="saved",sessionId=session['id'],row=dict(session['rows'][1],status='manual',text='50대'))
        assert page.locator(".segment").count()==0
        click("[data-filter=all]")
        click("article [data-go=edit]")
        page.fill(".editing textarea","점검 완료")
        click("article [data-go=save]")
        assert last('edit')['value']=='점검 완료'
        send(type='saved',sessionId=session['id'],row=dict(session['rows'][0],status='manual',text='점검 완료'))
        page.fill('#query','50대')
        assert page.locator(".segment").count()==1
        for fmt in ['json','txt','srt','md']:
            click('[data-go=export]')
            click('[data-export='+fmt+']')
            assert last('export')['value']==fmt
        click('[data-go=demo]')
        click('article[data-id="1"] [data-pick=b]')
        assert page.locator('article[data-id="1"] .tag').inner_text()=='직접 확정'
        assert not errors,errors
        print("UI bridge, recording, playback, editing, filters, model list, export and HTML escaping passed")
        browser.close()

if __name__ == "__main__":
    run()
