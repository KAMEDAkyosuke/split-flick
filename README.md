# split-flick

[steamos-jp-ime](https://github.com/KAMEDAkyosuke/steamos-jp-ime) の split-flick（左手で行、右手でフリック）入力を iPhone で練習するタイピングゲームです。

## 遊び方

iPhone を横に持ち、両手の親指で入力します。

左右のパッドは Steam Controller（34.5mm 角）または Steam Deck（32.5mm 角）のトラックパッドと同じ大きさで表示します。split-flick と同じく、左パッドは中央 50% にキーを割り当て、その外側は端のキーとして扱います。右パッドはパッド幅の 12% より短い動きをタップとみなします。画面の密度は解像度から判定していて、わからない機種は 460ppi として扱います。

- **左半分**: 3×4 のキー（あ か さ / た な は / ま や ら / ゛゜小 わ 、。）を触って行を選びます。指を離しても選んだ行はそのままです。
- **右半分**: フリックで段を選びます。タップ あ・← い・↑ う・→ え・↓ お。指を離したときに入力されます。
- **濁点・半濁点・小文字・長音**: 文字を打ってから「゛゜小」キーで付けます（タップ ゛・← ゜・↑ 小・→ ー）。

モードは「単語」（ひらがなの単語）と「ランダムかな」の2つで、どちらも60秒間に正しく打てた文字数を競います。ガイド表示をオンにすると、次に触るキーと方向が黄色で示されます。

## ビルド

iOS 27 以上が対象で、Xcode 27 以降が必要です。

```sh
brew install xcodegen
xcodegen generate
open SplitFlick.xcodeproj
```

テスト:

```sh
xcodebuild -scheme SplitFlick -destination 'platform=iOS Simulator,name=iPhone 18 Pro' test
```
